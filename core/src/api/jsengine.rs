//! Exécution du player préparé ([`super::jsplayer`]) dans le moteur JS pur Rust
//! `boa_engine`, pour transformer les paramètres `s` et `n`.
//!
//! **Processus enfant** : évaluer le player (~2,6 Mo de JS) prend ~5 s et fait
//! monter la mémoire à ~300 Mo en pointe (~90 Mo ensuite, que l'allocateur ne rend
//! pas). Pour garder l'interface sous 200 Mo, l'application lance
//! `yurust.exe --js-solver` ([`serve_stdio`]) : il charge le script une
//! fois, répond aux requêtes (une ligne JSON par requête / réponse sur
//! stdin / stdout) et **quitte après [`CHILD_IDLE`] d'inactivité** ; il est relancé
//! à la demande. Hors de l'exe de l'application (tests `cargo test`), le moteur
//! tourne sur un thread dédié du processus courant ([`Mode::InProcess`]).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context as _, Result};
use boa_engine::{js_string, Context, JsValue, Source};
use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

/// Argument de ligne de commande du processus enfant.
pub const CHILD_ARG: &str = "--js-solver";
/// Le processus enfant quitte après ce délai sans requête.
pub const CHILD_IDLE: Duration = Duration::from_secs(120);
/// Délai maximal d'une requête (chargement du player compris).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);
/// Pile du thread qui exécute boa (le parseur et l'interpréteur sont récursifs).
pub const ENGINE_STACK: usize = 64 * 1024 * 1024;

/// Résultat de la transformation : nouvelles valeurs de `s` et `n`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Solved {
    pub sig: Option<String>,
    pub n: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Request {
    script_path: PathBuf,
    sig: Option<String>,
    n: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Response {
    ok: Option<Solved>,
    err: Option<String>,
}

/// Contexte boa chargé avec un script préparé.
pub struct Engine {
    ctx: Context,
    script_path: Option<PathBuf>,
}

impl Engine {
    pub fn new() -> Self {
        Engine { ctx: Context::default(), script_path: None }
    }

    /// Évalue `script` (sortie de `jsplayer::prepare`) dans un contexte neuf.
    pub fn load_script(&mut self, script: &str) -> Result<()> {
        let mut ctx = Context::default();
        ctx.eval(Source::from_bytes(script.as_bytes()))
            .map_err(|e| anyhow!("évaluation du player : {e}"))?;
        self.ctx = ctx;
        self.script_path = None;
        Ok(())
    }

    fn ensure_loaded(&mut self, path: &Path) -> Result<()> {
        if self.script_path.as_deref() == Some(path) {
            return Ok(());
        }
        let script = std::fs::read_to_string(path).with_context(|| format!("lecture de {}", path.display()))?;
        self.load_script(&script)?;
        self.script_path = Some(path.to_path_buf());
        Ok(())
    }

    /// Appelle `__ytSolve(sig, n)` du script chargé.
    pub fn solve(&mut self, sig: Option<&str>, n: Option<&str>) -> Result<Solved> {
        let ctx = &mut self.ctx;
        let f = ctx
            .global_object()
            .get(js_string!("__ytSolve"), ctx)
            .map_err(|e| anyhow!("__ytSolve : {e}"))?;
        let f = f.as_callable().ok_or_else(|| anyhow!("__ytSolve absent (script non chargé)"))?.clone();
        let arg = |v: Option<&str>| v.map(|s| JsValue::from(js_string!(s))).unwrap_or_else(JsValue::undefined);
        let r = f
            .call(&JsValue::undefined(), &[arg(sig), arg(n)], ctx)
            .map_err(|e| anyhow!("solveur JS : {e}"))?;
        let json = r
            .to_string(ctx)
            .map_err(|e| anyhow!("résultat du solveur : {e}"))?
            .to_std_string_escaped();
        let solved: Solved = serde_json::from_str(&json).with_context(|| format!("résultat du solveur illisible : {json}"))?;
        if sig.is_some() && solved.sig.is_none() {
            bail!("le solveur n'a pas transformé la signature");
        }
        if n.is_some() && solved.n.is_none() {
            bail!("le solveur n'a pas transformé n");
        }
        Ok(solved)
    }

    fn handle(&mut self, req: &Request) -> Result<Solved> {
        self.ensure_loaded(&req.script_path)?;
        self.solve(req.sig.as_deref(), req.n.as_deref())
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Boucle du processus enfant `--js-solver` : une requête JSON par ligne sur
/// stdin, une réponse par ligne sur stdout. Quitte à la fin de stdin ou après
/// [`CHILD_IDLE`] sans requête.
pub fn serve_stdio() -> i32 {
    // Le thread principal Windows n'a qu'1 Mo de pile : boa tourne sur un thread dédié.
    match std::thread::Builder::new().name("js-solver".into()).stack_size(ENGINE_STACK).spawn(serve_stdio_inner) {
        Ok(h) => h.join().unwrap_or(1),
        Err(_) => 1,
    }
}

fn serve_stdio_inner() -> i32 {
    let last = Arc::new(AtomicU64::new(now_ms()));
    let busy = Arc::new(AtomicU64::new(0));
    {
        let (last, busy) = (Arc::clone(&last), Arc::clone(&busy));
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(5));
            let idle = now_ms().saturating_sub(last.load(Ordering::Relaxed));
            if busy.load(Ordering::Relaxed) == 0 && idle > CHILD_IDLE.as_millis() as u64 {
                std::process::exit(0);
            }
        });
    }
    let mut engine = Engine::new();
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        busy.store(1, Ordering::Relaxed);
        let resp = match serde_json::from_str::<Request>(&line) {
            Ok(req) => match engine.handle(&req) {
                Ok(s) => Response { ok: Some(s), err: None },
                Err(e) => Response { ok: None, err: Some(format!("{e:#}")) },
            },
            Err(e) => Response { ok: None, err: Some(format!("requête illisible : {e}")) },
        };
        busy.store(0, Ordering::Relaxed);
        last.store(now_ms(), Ordering::Relaxed);
        let Ok(text) = serde_json::to_string(&resp) else { break };
        if writeln!(out, "{text}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
    0
}

/// Où exécuter le moteur.
#[derive(Clone, Debug)]
pub enum Mode {
    /// Processus enfant : `exe --js-solver`.
    Child(PathBuf),
    /// Thread dédié du processus courant (tests).
    InProcess,
}

impl Mode {
    /// Toujours un thread interne sur Android (pas de sous-processus).
    #[cfg(target_os = "android")]
    pub fn auto() -> Mode {
        Mode::InProcess
    }

    /// Enfant si l'exécutable courant est l'application, sinon thread interne.
    #[cfg(not(target_os = "android"))]
    pub fn auto() -> Mode {
        match std::env::current_exe() {
            Ok(p)
                if p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("yurust")) =>
            {
                Mode::Child(p)
            }
            _ => Mode::InProcess,
        }
    }
}

type Job = (Request, Sender<Result<Solved>>);

struct ChildProc {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
}

enum Backend {
    None,
    Child(ChildProc),
    Thread(Sender<Job>),
}

/// Côté application : envoie les requêtes au moteur (enfant ou thread).
pub struct Solver {
    mode: Mode,
    backend: Mutex<Backend>,
}

impl Solver {
    pub fn new(mode: Mode) -> Self {
        Solver { mode, backend: Mutex::new(Backend::None) }
    }

    /// Transforme `sig` / `n` avec le player préparé enregistré dans `script_path`.
    pub fn solve(&self, script_path: &Path, sig: Option<&str>, n: Option<&str>) -> Result<Solved> {
        let req = Request { script_path: script_path.to_path_buf(), sig: sig.map(str::to_string), n: n.map(str::to_string) };
        let mut backend = self.backend.lock();
        // Un enfant peut avoir quitté pour inactivité : une nouvelle tentative suffit.
        for attempt in 0..2 {
            if matches!(*backend, Backend::None) {
                *backend = self.start()?;
            }
            match self.send(&mut backend, &req) {
                Ok(r) => return r,
                Err(e) => {
                    log::info!("moteur JS indisponible ({e:#}), relance (tentative {})", attempt + 1);
                    if let Backend::Child(c) = &mut *backend {
                        let _ = c.child.kill();
                    }
                    *backend = Backend::None;
                }
            }
        }
        bail!("le moteur JS ne répond pas")
    }

    fn start(&self) -> Result<Backend> {
        match &self.mode {
            Mode::InProcess => {
                let (tx, rx) = crossbeam_channel::unbounded::<Job>();
                std::thread::Builder::new()
                    .name("js-solver".into())
                    .stack_size(ENGINE_STACK)
                    .spawn(move || {
                        let mut engine = Engine::new();
                        for (req, reply) in rx {
                            let _ = reply.send(engine.handle(&req));
                        }
                    })
                    .context("thread du moteur JS")?;
                Ok(Backend::Thread(tx))
            }
            Mode::Child(exe) => {
                let mut cmd = Command::new(exe);
                cmd.arg(CHILD_ARG).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    cmd.creation_flags(CREATE_NO_WINDOW);
                }
                let mut child = cmd.spawn().with_context(|| format!("lancement de {} {CHILD_ARG}", exe.display()))?;
                let stdin = child.stdin.take().ok_or_else(|| anyhow!("stdin du moteur JS"))?;
                let stdout = child.stdout.take().ok_or_else(|| anyhow!("stdout du moteur JS"))?;
                let (tx, lines) = bounded::<String>(4);
                std::thread::spawn(move || {
                    for line in BufReader::new(stdout).lines() {
                        let Ok(line) = line else { break };
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                });
                log::info!("moteur JS : processus enfant lancé (pid {})", child.id());
                Ok(Backend::Child(ChildProc { child, stdin, lines }))
            }
        }
    }

    /// `Err` = moteur à relancer ; `Ok(Err)` = erreur du solveur (à remonter).
    fn send(&self, backend: &mut Backend, req: &Request) -> Result<Result<Solved>> {
        match backend {
            Backend::None => bail!("moteur non démarré"),
            Backend::Thread(tx) => {
                let (rtx, rrx) = bounded(1);
                let job = Request { script_path: req.script_path.clone(), sig: req.sig.clone(), n: req.n.clone() };
                tx.send((job, rtx)).map_err(|_| anyhow!("thread du moteur arrêté"))?;
                rrx.recv_timeout(REQUEST_TIMEOUT).map_err(|_| anyhow!("délai dépassé"))
            }
            Backend::Child(c) => {
                // Réponses périmées éventuelles (requête précédente expirée).
                while c.lines.try_recv().is_ok() {}
                let line = serde_json::to_string(req)?;
                writeln!(c.stdin, "{line}").and_then(|_| c.stdin.flush()).context("écriture vers le moteur")?;
                let started = Instant::now();
                let text = c.lines.recv_timeout(REQUEST_TIMEOUT).map_err(|_| anyhow!("pas de réponse"))?;
                log::debug!("moteur JS : réponse en {:?}", started.elapsed());
                let resp: Response = serde_json::from_str(&text).context("réponse du moteur illisible")?;
                Ok(match (resp.ok, resp.err) {
                    (Some(s), _) => Ok(s),
                    (None, Some(e)) => Err(anyhow!(e)),
                    (None, None) => Err(anyhow!("réponse vide du moteur")),
                })
            }
        }
    }
}

impl Drop for Solver {
    fn drop(&mut self) {
        if let Backend::Child(c) = &mut *self.backend.lock() {
            let _ = c.child.kill();
        }
    }
}

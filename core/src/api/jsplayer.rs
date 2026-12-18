//! Préparation du player JavaScript de YouTube (`base.js`) pour transformer les
//! paramètres `s` (signatureCipher) et `n` des URLs de flux.
//!
//! Même méthode que le solveur EJS de yt-dlp (fin 2026) : le player est fortement
//! obfusqué (flot de contrôle aplati, tableau global de chaînes), extraire les
//! fonctions par expression régulière n'est plus possible. On garde donc **tout**
//! le corps de l'IIFE du player, sauf les instructions-expressions de haut niveau
//! qui ne sont pas des affectations (ce sont elles qui touchent au DOM), puis on
//! repère la fonction qui construit l'URL d'un flux : c'est celle dont le corps
//! contient l'instruction `x.set("alr","yes");`. Appelée avec
//! `(url, "s", sig)`, elle renvoie un objet URL ; après `set("n", n)` et l'appel
//! de la première méthode de son prototype (hors `constructor/set/get/clone`), les
//! paramètres `s` et `n` sont transformés.
//!
//! Le script produit par [`prepare`] est autonome : exécuté dans un moteur JS
//! (voir `jsengine`), il définit `globalThis.__ytSolve(sig, n)` qui renvoie le JSON
//! `{"sig": …, "n": …}`. Ce module est pur (aucun réseau, aucun moteur JS) : il est
//! testé sur un `base.js` réel enregistré en fixture.

use anyhow::{anyhow, bail, Result};

/// Player préparé : script exécutable + `signatureTimestamp` à envoyer à `player`.
#[derive(Clone, Debug)]
pub struct PreparedPlayer {
    pub script: String,
    pub signature_timestamp: u32,
    /// Nombre de fonctions candidates trouvées (au moins 1).
    pub candidates: usize,
}

/// Environnement minimal attendu par le player (repris de yt-dlp/ejs `setup.ts`).
const SETUP: &str = r#"if (typeof globalThis.XMLHttpRequest === "undefined") { globalThis.XMLHttpRequest = { prototype: {} }; }
globalThis.location = { hash: "", host: "www.youtube.com", hostname: "www.youtube.com", href: "https://www.youtube.com/watch?v=yt-dlp-wins", origin: "https://www.youtube.com", password: "", pathname: "/watch", port: "", protocol: "https:", search: "?v=yt-dlp-wins", username: "" };
if (typeof globalThis.document === "undefined") { globalThis.document = Object.create(null); }
if (typeof globalThis.navigator === "undefined") { globalThis.navigator = Object.create(null); }
if (typeof globalThis.self === "undefined") { globalThis.self = globalThis; }
if (typeof globalThis.window === "undefined") { globalThis.window = globalThis; }
"#;

/// Code ajouté à la fin du corps de l'IIFE (accès aux fonctions locales).
/// `__YT_CANDIDATES__` est remplacé par la liste des fonctions candidates.
const SOLVER: &str = r#"
globalThis.__ytSolve = (function (candidates) {
  function one(f, sig, n) {
    var url = f("https://youtube.com/watch?v=yt-dlp-wins", "s", sig ? encodeURIComponent(sig) : undefined);
    url.set("n", n);
    var proto = Object.getPrototypeOf(url);
    var keys = Object.keys(proto).concat(Object.getOwnPropertyNames(proto));
    for (var i = 0; i < keys.length; i++) {
      var key = keys[i];
      if (["constructor", "set", "get", "clone"].indexOf(key) < 0) { url[key](); break; }
    }
    var s = url.get("s");
    var nn = url.get("n");
    return JSON.stringify({ sig: s ? decodeURIComponent(s) : null, n: nn == null ? null : nn });
  }
  return function (sig, n) {
    var results = [], errors = [];
    for (var i = 0; i < candidates.length; i++) {
      try {
        var r = one(candidates[i], sig, n);
        if (results.indexOf(r) < 0) results.push(r);
      } catch (e) { errors.push(String(e)); }
    }
    if (results.length === 0) throw new Error("aucune solution : " + errors.join(", "));
    if (results.length !== 1) throw new Error("solutions divergentes : " + results.join(", "));
    return results[0];
  };
})([__YT_CANDIDATES__]);
"#;

/// Identifiant de version du player dans une URL `/s/player/<id>/…`.
pub fn player_id_from_url(url: &str) -> Option<&str> {
    let rest = url.split("/s/player/").nth(1)?;
    let id = rest.split('/').next()?;
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')).then_some(id)
}

/// Extrait l'id du player du script `https://www.youtube.com/iframe_api`
/// (`…player\/a5c2aafe\/www-widgetapi…`).
pub fn player_id_from_iframe_api(js: &str) -> Option<String> {
    let unescaped = js.replace("\\/", "/");
    player_id_from_url(&unescaped).map(str::to_string)
}

/// `signatureTimestamp` du player (`signatureTimestamp:20760` ou `sts:20760`).
pub fn signature_timestamp(js: &str) -> Option<u32> {
    for key in ["signatureTimestamp:", "sts:"] {
        let mut from = 0;
        while let Some(i) = js[from..].find(key) {
            let start = from + i + key.len();
            let digits: String = js[start..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<u32>() {
                if v > 10_000 {
                    return Some(v);
                }
            }
            from = start;
        }
    }
    None
}

/// Prépare le player (voir la documentation du module).
pub fn prepare(js: &str) -> Result<PreparedPlayer> {
    let signature_timestamp =
        signature_timestamp(js).ok_or_else(|| anyhow!("signatureTimestamp introuvable dans le player"))?;
    let (body_start, body_end) = iife_body(js)?;
    let mut body = &js[body_start..body_end];
    // `var window=this;` : on le saute (le shim définit `window`).
    if let Some(rest) = body.strip_prefix("var window=this;") {
        body = rest;
    }

    let statements = split_top_level(body);
    if statements.len() < 100 {
        bail!("structure du player inattendue ({} instructions)", statements.len());
    }
    let mut script = String::with_capacity(js.len() + 4096);
    script.push_str(SETUP);
    script.push_str("var _yt_player={};(function(g){\n");
    let mut candidates: Vec<String> = Vec::new();
    for st in &statements {
        let t = st.trim();
        if t.is_empty() || !keep_statement(t) {
            continue;
        }
        if let Some(name) = solver_candidate(t) {
            if !candidates.contains(&name) {
                candidates.push(name);
            }
        }
        script.push_str(t);
        if !t.ends_with(';') && !t.ends_with('}') {
            script.push(';');
        }
        script.push('\n');
    }
    if candidates.is_empty() {
        bail!("fonction de construction d'URL (\"alr\",\"yes\") introuvable dans le player");
    }
    script.push_str(&SOLVER.replace("__YT_CANDIDATES__", &candidates.join(",")));
    script.push_str("})(_yt_player);\n");
    Ok(PreparedPlayer { script, signature_timestamp, candidates: candidates.len() })
}

/// Bornes du corps de `(function(g){ … })(_yt_player);`.
fn iife_body(js: &str) -> Result<(usize, usize)> {
    let open = js
        .find("(function(g){")
        .ok_or_else(|| anyhow!("IIFE du player introuvable"))?;
    let start = open + "(function(g){".len();
    let end = js
        .rfind("})(_yt_player)")
        .filter(|&e| e > start)
        .ok_or_else(|| anyhow!("fin de l'IIFE du player introuvable"))?;
    Ok((start, end))
}

// --------------------------------------------------------------------------
// Analyse lexicale minimale (assez pour découper le code minifié de Closure).
// --------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Word,
    Str,
    Template,
    Regex,
    Punct,
    Open,
    Close,
}

#[derive(Clone, Copy, Debug)]
struct Tok {
    kind: Kind,
    start: usize,
    end: usize,
    /// Profondeur d'imbrication (`(`, `[`, `{`) avant le jeton.
    depth: usize,
}

/// Mots-clés après lesquels un `/` commence une expression régulière.
const REGEX_AFTER_WORDS: [&str; 14] = [
    "return", "typeof", "instanceof", "in", "of", "new", "delete", "void", "throw", "case", "do", "else", "yield",
    "await",
];

const PUNCTS: [&str; 46] = [
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=", "<=", ">=", "&&",
    "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "**", "<<", ">>", "+", "-", "*",
    "/", "%", "&", "|", "^", "!", "~", "?", ":", "=",
];

struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
    depth: usize,
    prev: Option<(Kind, usize, usize)>,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Lexer { src: src.as_bytes(), pos: 0, depth: 0, prev: None }
    }

    fn regex_allowed(&self) -> bool {
        match self.prev {
            None => true,
            Some((Kind::Word, s, e)) => {
                let w = std::str::from_utf8(&self.src[s..e]).unwrap_or("");
                REGEX_AFTER_WORDS.contains(&w)
            }
            Some((Kind::Punct, s, e)) => !matches!(&self.src[s..e], b"++" | b"--"),
            Some((Kind::Open, _, _)) => true,
            Some(_) => false,
        }
    }

    fn skip_ws_and_comments(&mut self) -> bool {
        let mut newline = false;
        while self.pos < self.src.len() {
            let c = self.src[self.pos];
            if c == b'\n' {
                newline = true;
                self.pos += 1;
            } else if c.is_ascii_whitespace() {
                self.pos += 1;
            } else if c == b'/' && self.src.get(self.pos + 1) == Some(&b'/') {
                while self.pos < self.src.len() && self.src[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else if c == b'/' && self.src.get(self.pos + 1) == Some(&b'*') {
                let rest = &self.src[self.pos + 2..];
                let end = rest.windows(2).position(|w| w == b"*/").map(|p| p + 4).unwrap_or(rest.len() + 2);
                if self.src[self.pos..self.pos + end.min(self.src.len() - self.pos)].contains(&b'\n') {
                    newline = true;
                }
                self.pos = (self.pos + end).min(self.src.len());
            } else {
                break;
            }
        }
        newline
    }

    fn skip_string(&mut self, quote: u8) {
        self.pos += 1;
        while self.pos < self.src.len() {
            let c = self.src[self.pos];
            self.pos += 1;
            if c == b'\\' {
                self.pos += 1;
            } else if c == quote {
                return;
            }
        }
    }

    fn skip_regex(&mut self) {
        self.pos += 1;
        let mut in_class = false;
        while self.pos < self.src.len() {
            let c = self.src[self.pos];
            self.pos += 1;
            match c {
                b'\\' => self.pos += 1,
                b'[' => in_class = true,
                b']' => in_class = false,
                b'/' if !in_class => break,
                b'\n' => break,
                _ => {}
            }
        }
        while self.pos < self.src.len() && (self.src[self.pos].is_ascii_alphanumeric()) {
            self.pos += 1;
        }
    }

    /// Saute un gabarit `` `…${expr}…` `` (expressions imbriquées comprises).
    fn skip_template(&mut self) {
        self.pos += 1;
        while self.pos < self.src.len() {
            let c = self.src[self.pos];
            if c == b'\\' {
                self.pos += 2;
            } else if c == b'`' {
                self.pos += 1;
                return;
            } else if c == b'$' && self.src.get(self.pos + 1) == Some(&b'{') {
                self.pos += 2;
                // Lexe l'expression jusqu'à l'accolade fermante correspondante.
                let saved_depth = self.depth;
                let saved_prev = self.prev;
                self.depth = 0;
                self.prev = None;
                loop {
                    let Some(t) = self.next_token() else { break };
                    if t.kind == Kind::Close && self.depth == 0 && self.src[t.start] == b'}' {
                        // `next_token` a ramené la profondeur sous zéro : c'est notre `}`.
                        break;
                    }
                }
                self.depth = saved_depth;
                self.prev = saved_prev;
            } else {
                self.pos += 1;
            }
        }
    }

    fn next_token(&mut self) -> Option<Tok> {
        self.next_token_nl().map(|(t, _)| t)
    }

    /// Jeton suivant et indicateur « saut de ligne avant le jeton ».
    fn next_token_nl(&mut self) -> Option<(Tok, bool)> {
        let nl = self.skip_ws_and_comments();
        if self.pos >= self.src.len() {
            return None;
        }
        let start = self.pos;
        let depth = self.depth;
        let c = self.src[start];
        let kind = match c {
            b'"' | b'\'' => {
                self.skip_string(c);
                Kind::Str
            }
            b'`' => {
                self.skip_template();
                Kind::Template
            }
            b'(' | b'[' | b'{' => {
                self.pos += 1;
                self.depth += 1;
                Kind::Open
            }
            b')' | b']' | b'}' => {
                self.pos += 1;
                if self.depth == 0 {
                    // `}` fermant une expression de gabarit (voir `skip_template`).
                    self.prev = Some((Kind::Close, start, self.pos));
                    return Some((Tok { kind: Kind::Close, start, end: self.pos, depth: 0 }, nl));
                }
                self.depth -= 1;
                Kind::Close
            }
            b'/' if self.regex_allowed() => {
                self.skip_regex();
                Kind::Regex
            }
            b';' | b',' => {
                self.pos += 1;
                Kind::Punct
            }
            b'.' if !self.src.get(start + 1).is_some_and(u8::is_ascii_digit) => {
                if self.src[start..].starts_with(b"...") {
                    self.pos += 3;
                } else {
                    self.pos += 1;
                }
                Kind::Punct
            }
            _ if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c == b'.' || c >= 0x80 || c == b'\\' => {
                // Toujours avancer d'au moins un octet (`.5`, `\u…`).
                self.pos += if c == b'\\' { 2 } else { 1 };
                let numeric = c.is_ascii_digit() || c == b'.';
                while self.pos < self.src.len() {
                    let d = self.src[self.pos];
                    if d.is_ascii_alphanumeric() || d == b'_' || d == b'$' || d >= 0x80 || d == b'\\' {
                        self.pos += 1;
                    } else if d == b'.' && numeric {
                        self.pos += 1;
                    } else if (d == b'+' || d == b'-')
                        && numeric
                        && matches!(self.src[self.pos - 1], b'e' | b'E')
                        && !self.src[start..self.pos].iter().any(|&x| x == b'x' || x == b'X')
                    {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                Kind::Word
            }
            _ => {
                let rest = &self.src[start..];
                let len = PUNCTS
                    .iter()
                    .find(|p| rest.starts_with(p.as_bytes()))
                    .map(|p| p.len())
                    .unwrap_or(1);
                self.pos += len;
                Kind::Punct
            }
        };
        self.pos = self.pos.min(self.src.len());
        self.prev = Some((kind, start, self.pos));
        Some((Tok { kind, start, end: self.pos, depth }, nl))
    }
}

/// Découpe le corps en instructions de haut niveau : fin sur `;` à la profondeur 0,
/// ou sur un saut de ligne après une `}` fermant la profondeur 0.
fn split_top_level(body: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut lx = Lexer::new(body);
    let mut stmt_start = 0usize;
    let mut last_close_at_zero = false;
    while let Some((t, nl)) = lx.next_token_nl() {
        if nl && last_close_at_zero && t.depth == 0 {
            out.push(&body[stmt_start..t.start]);
            stmt_start = t.start;
            // Après une instruction, un `/` commence une regex.
            lx.prev = None;
        }
        last_close_at_zero = t.kind == Kind::Close && lx.depth == 0 && t.depth == 1;
        if t.kind == Kind::Punct && t.depth == 0 && &body[t.start..t.end] == ";" {
            out.push(&body[stmt_start..t.end]);
            stmt_start = t.end;
            lx.prev = None;
            last_close_at_zero = false;
        }
    }
    if stmt_start < body.len() && !body[stmt_start..].trim().is_empty() {
        out.push(&body[stmt_start..]);
    }
    out
}

const KEEP_KEYWORDS: [&str; 13] = [
    "var", "let", "const", "function", "class", "if", "for", "while", "do", "try", "switch", "async", "label",
];

/// `true` si l'instruction est conservée (règle d'EJS : toutes les instructions
/// sauf les instructions-expressions qui ne sont ni une affectation ni un littéral).
fn keep_statement(t: &str) -> bool {
    if t.starts_with("'use strict'") || t.starts_with("\"use strict\"") || t.starts_with('{') {
        return true;
    }
    let word: String = t.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$').collect();
    if KEEP_KEYWORDS.contains(&word.as_str()) && word != "async" && word != "label" {
        return true;
    }
    if word == "async" && t[5..].trim_start().starts_with("function") {
        return true;
    }
    is_assignment(t)
}

/// L'instruction est-elle une affectation `cible = …` (cible : identifiant suivi
/// d'accès `.x` / `[…]`), sans virgule de niveau 0 (sinon c'est une séquence) ?
fn is_assignment(t: &str) -> bool {
    let mut lx = Lexer::new(t);
    let Some(first) = lx.next_token() else { return false };
    if first.kind != Kind::Word || first.start != 0 {
        return false;
    }
    let w = &t[first.start..first.end];
    if w.as_bytes()[0].is_ascii_digit()
        || ["new", "delete", "void", "typeof", "this", "super", "await", "yield", "throw", "return"].contains(&w)
    {
        return false;
    }
    // Chaîne d'accès membres.
    let op = loop {
        let Some(tok) = lx.next_token() else { return false };
        let s = &t[tok.start..tok.end];
        match (tok.kind, s) {
            (Kind::Punct, ".") => {
                let Some(n) = lx.next_token() else { return false };
                if n.kind != Kind::Word {
                    return false;
                }
            }
            (Kind::Open, "[") => {
                let d = tok.depth;
                loop {
                    let Some(n) = lx.next_token() else { return false };
                    if n.kind == Kind::Close && n.depth == d + 1 {
                        break;
                    }
                }
            }
            (Kind::Punct, _) => break s,
            _ => return false,
        }
    };
    let assign_ops = [
        "=", "+=", "-=", "*=", "/=", "%=", "**=", "<<=", ">>=", ">>>=", "&=", "|=", "^=", "&&=", "||=", "??=",
    ];
    if !assign_ops.contains(&op) {
        return false;
    }
    while let Some(tok) = lx.next_token() {
        if tok.depth == 0 && tok.kind == Kind::Punct && &t[tok.start..tok.end] == "," {
            return false;
        }
    }
    true
}

/// Nom de la fonction si l'instruction définit une fonction (non `async`) dont le
/// corps contient directement `x.set("alr","yes");`.
fn solver_candidate(t: &str) -> Option<String> {
    const MARK: &str = ".set(\"alr\",\"yes\")";
    if !t.contains(MARK) {
        return None;
    }
    // Formes : `NAME=function(`, `var NAME=function(`, `function NAME(`.
    let (name, after_name) = if let Some(rest) = t.strip_prefix("function ") {
        let n: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$').collect();
        let tail = rest[n.len()..].trim_start();
        if n.is_empty() || !tail.starts_with('(') {
            return None;
        }
        (n, tail)
    } else {
        let rest = t.strip_prefix("var ").unwrap_or(t);
        let n: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$' || *c == '.')
            .collect();
        let tail = rest[n.len()..].trim_start().strip_prefix('=')?.trim_start();
        if n.is_empty() || !tail.starts_with("function") {
            return None;
        }
        (n, tail)
    };
    // L'instruction marquée doit être au premier niveau du corps de la fonction :
    // profondeur 1 relative à `after_name`, précédée de `{` ou `;`.
    let mut lx = Lexer::new(after_name);
    let mut prev: Option<Tok> = None;
    let mut body_depth: Option<usize> = None;
    while let Some(tok) = lx.next_token() {
        let s = &after_name[tok.start..tok.end];
        if body_depth.is_none() && tok.kind == Kind::Open && s == "{" && tok.depth == 0 {
            body_depth = Some(1);
        }
        if let (Some(bd), Kind::Word) = (body_depth, tok.kind) {
            if tok.depth == bd && after_name[tok.end..].starts_with(MARK) {
                let before = prev.map(|p| &after_name[p.start..p.end]);
                if matches!(before, Some(";") | Some("{")) {
                    return Some(name);
                }
            }
        }
        prev = Some(tok);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_filter_small_program() {
        let body = "'use strict';var a=1,b=/x;y/g;c=function(){return`${a}/${b}`};d();e.f[0]=2;\nfunction h(){}\ni=j,k();l={m:';'}\n";
        let st: Vec<&str> = split_top_level(body).into_iter().map(str::trim).collect();
        assert_eq!(
            st,
            vec![
                "'use strict';",
                "var a=1,b=/x;y/g;",
                "c=function(){return`${a}/${b}`};",
                "d();",
                "e.f[0]=2;",
                "function h(){}",
                "i=j,k();",
                "l={m:';'}"
            ]
        );
        let kept: Vec<&str> = st.iter().copied().filter(|t| keep_statement(t)).collect();
        assert_eq!(
            kept,
            vec!["'use strict';", "var a=1,b=/x;y/g;", "c=function(){return`${a}/${b}`};", "e.f[0]=2;", "function h(){}", "l={m:';'}"]
        );
    }

    #[test]
    fn assignment_detection() {
        assert!(is_assignment("g.k[w[2]]=function(a){return a};"));
        assert!(is_assignment("a+=1;"));
        assert!(!is_assignment("a==1;"));
        assert!(!is_assignment("a.b(c=1);"));
        assert!(!is_assignment("new X;"));
        assert!(!is_assignment("a=1,b=2;"));
        assert!(is_assignment("a=function(){x(1,2)};"));
    }

    #[test]
    fn candidate_detection() {
        let t = "Bs=function(a,b=\"\",c=\"\"){a=new g.zs(a,!0);a.set(\"alr\",\"yes\");c&&(c=Xn(64,6667,Xn(43,1136,c)),a[w[2]](b,As(59,6398,c)));return a};";
        assert_eq!(solver_candidate(t).as_deref(), Some("Bs"));
        let not_direct = "g.oI=function(a){var d=new WH(b);d.get(\"alr\")||d.set(\"alr\",\"yes\");return d};";
        assert_eq!(solver_candidate(not_direct), None);
        let asyncf = "CP=async function(a,b){var c=vP(a);c.set(\"alr\",\"yes\");return c};";
        assert_eq!(solver_candidate(asyncf), None);
        assert_eq!(solver_candidate("function F(a){a.set(\"alr\",\"yes\");return a}").as_deref(), Some("F"));
    }

    #[test]
    fn ids_and_sts() {
        assert_eq!(
            player_id_from_url("https://www.youtube.com/s/player/a5c2aafe/player_ias.vflset/en_US/base.js"),
            Some("a5c2aafe")
        );
        assert_eq!(
            player_id_from_iframe_api(r#"var scriptUrl = 'https:\/\/www.youtube.com\/s\/player\/a5c2aafe\/www-widgetapi.vflset\/www-widgetapi.js';"#)
                .as_deref(),
            Some("a5c2aafe")
        );
        assert_eq!(signature_timestamp("x={signatureTimestamp:20760,y:1}"), Some(20760));
        assert_eq!(signature_timestamp("nothing"), None);
    }
}

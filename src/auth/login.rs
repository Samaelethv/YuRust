//! Fenêtre de connexion Google (tao + wry / WebView2), ouverte une seule fois.

use super::Session;
use anyhow::{anyhow, Result};
use std::path::Path;
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::window::WindowBuilder;
use wry::{PageLoadEvent, WebContext, WebViewBuilder, WebViewBuilderExtWindows};

const LOGIN_URL: &str =
    "https://accounts.google.com/ServiceLogin?service=youtube&continue=https://music.youtube.com/";
/// Google refuse la connexion dans un WebView2 détecté (UA Chromium + client hints
/// « Microsoft Edge WebView2 »). On se présente comme Firefox et on coupe les
/// client hints (voir `BROWSER_ARGS`) : astuce courante des apps de bureau.
pub(crate) const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:145.0) Gecko/20100101 Firefox/145.0";
/// Arguments Chromium : désactive Sec-CH-UA (qui trahit WebView2) et le marqueur
/// d'automatisation, en gardant les valeurs par défaut de wry.
pub(crate) const BROWSER_ARGS: &str = "--disable-features=UserAgentClientHint,msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-blink-features=AutomationControlled";
const YTCFG_SCRIPT: &str = "(function(){try{var d=(window.ytcfg&&window.ytcfg.data_)||{};\
return JSON.stringify({v:d.VISITOR_DATA||null,d:d.DATASYNC_ID||null});}catch(e){return '{}';}})()";
const MAX_YTCFG_TRIES: u32 = 10;

#[derive(Debug)]
enum Msg {
    /// music.youtube.com a fini de charger.
    MusicLoaded,
    /// Résultat du script ytcfg (JSON déjà sérialisé).
    Ytcfg(String),
}

fn is_music(url: &str) -> bool {
    url.starts_with("https://music.youtube.com")
}

fn collect_cookies(webview: &wry::WebView) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for url in ["https://music.youtube.com/", "https://www.youtube.com/"] {
        if let Ok(list) = webview.cookies_for_url(url) {
            for c in list {
                if !out.iter().any(|(k, _)| k == c.name()) {
                    out.push((c.name().to_string(), c.value().to_string()));
                }
            }
        }
    }
    out
}

fn has_auth(cookies: &[(String, String)]) -> bool {
    cookies
        .iter()
        .any(|(k, v)| (k == "SAPISID" || k == "__Secure-3PAPISID") && !v.is_empty())
}

/// Décode le résultat de `evaluate_script_with_callback` (JSON d'une chaîne JSON).
fn parse_ytcfg(raw: &str) -> (Option<String>, Option<String>) {
    let inner: String = match serde_json::from_str(raw) {
        Ok(s) => s,
        Err(_) => return (None, None),
    };
    let v: serde_json::Value = serde_json::from_str(&inner).unwrap_or_default();
    let get = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    (get("v"), get("d"))
}

fn eval(wv: &wry::WebView, proxy: &EventLoopProxy<Msg>) {
    let p = proxy.clone();
    let _ = wv.evaluate_script_with_callback(YTCFG_SCRIPT, move |s| {
        let _ = p.send_event(Msg::Ytcfg(s));
    });
}

pub fn run(profile_dir: &Path) -> Result<Session> {
    std::fs::create_dir_all(profile_dir)?;
    let mut event_loop = EventLoopBuilder::<Msg>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title("Connexion à Google — YouTube Music")
        .with_inner_size(LogicalSize::new(520.0, 760.0))
        .build(&event_loop)
        .map_err(|e| anyhow!("création de la fenêtre impossible : {e}"))?;

    let mut ctx = WebContext::new(Some(profile_dir.to_path_buf()));
    let load_proxy = proxy.clone();
    let webview = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_url(LOGIN_URL)
        .with_user_agent(USER_AGENT)
        .with_additional_browser_args(BROWSER_ARGS)
        .with_on_page_load_handler(move |ev, url| {
            if matches!(ev, PageLoadEvent::Finished) && is_music(&url) {
                let _ = load_proxy.send_event(Msg::MusicLoaded);
            }
        })
        .build(&window)
        .map_err(|e| anyhow!("WebView2 indisponible : {e}"))?;

    let mut result: Option<Result<Session>> = None;
    let mut tries = 0u32;
    let mut pending = false; // un script ytcfg est en vol
    let mut retry_at: Option<Instant> = None;
    let mut last: Option<Session> = None;

    event_loop.run_return(|event, _, flow| {
        *flow = match retry_at {
            Some(t) => ControlFlow::WaitUntil(t),
            None => ControlFlow::Wait,
        };
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                // Fermeture manuelle : si une session authentifiée existe déjà, on la rend.
                result = Some(match last.take() {
                    Some(s) => Ok(s),
                    None => Err(anyhow!(
                        "fenêtre de connexion fermée avant la fin de la connexion"
                    )),
                });
                *flow = ControlFlow::Exit;
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                if retry_at.take().is_some() && !pending {
                    pending = true;
                    eval(&webview, &proxy);
                }
            }
            Event::UserEvent(Msg::MusicLoaded) => {
                let cookies = collect_cookies(&webview);
                if has_auth(&cookies) {
                    last = Some(Session { cookies, ..Default::default() });
                    if !pending {
                        pending = true;
                        tries = 0;
                        eval(&webview, &proxy);
                    }
                }
            }
            Event::UserEvent(Msg::Ytcfg(raw)) => {
                pending = false;
                tries += 1;
                let (v, d) = parse_ytcfg(&raw);
                if let Some(s) = last.as_mut() {
                    if v.is_some() {
                        s.visitor_data = v;
                    }
                    if d.is_some() {
                        s.datasync_id = d;
                    }
                    if s.visitor_data.is_some() || tries >= MAX_YTCFG_TRIES {
                        // Cookies rafraîchis une dernière fois (ils ont pu changer).
                        let fresh = collect_cookies(&webview);
                        if has_auth(&fresh) {
                            s.cookies = fresh;
                        }
                        result = last.take().map(Ok);
                        *flow = ControlFlow::Exit;
                    } else {
                        let t = Instant::now() + Duration::from_millis(500);
                        retry_at = Some(t);
                        *flow = ControlFlow::WaitUntil(t);
                    }
                }
            }
            _ => {}
        }
    });

    drop(webview);
    drop(window);
    result.unwrap_or_else(|| Err(anyhow!("boucle d'événements terminée sans session")))
}

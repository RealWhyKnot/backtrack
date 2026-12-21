use std::time::{Duration, Instant};

use tao::event::WindowEvent;

use crate::editor::open_in_browser;
use crate::page_view::{PageView, ViewEvent};
use crate::surface::{
    Engine, Switch, engine_for, engine_url, next_engine, set_hash_script, without_notices,
};
use crate::text;

pub(crate) trait WebPane {
    fn set_visible(&self, visible: bool);
    fn focus(&self);
    fn focus_parent(&self);
    fn run_script(&self, script: &str);
    fn load_url(&self, url: &str);
}

pub(crate) trait PagePane {
    fn show(&mut self) -> bool;
    fn hide(&mut self);
    fn set_busy(&mut self, busy: bool);
    fn set_hash(&mut self, hash: &str);
    fn flush_input(&mut self) {}
    fn pump(&mut self, woken: bool) -> Vec<ViewEvent>;
    fn next_wake(&self) -> Option<Instant>;
    fn window_event(&mut self, event: &WindowEvent<'_>);
    fn redraw(&mut self);
    fn close(&mut self) {}
}

impl PagePane for PageView {
    fn show(&mut self) -> bool {
        PageView::show(self)
    }

    fn hide(&mut self) {
        PageView::hide(self);
    }

    fn set_busy(&mut self, busy: bool) {
        PageView::set_busy(self, busy);
    }

    fn set_hash(&mut self, hash: &str) {
        PageView::set_hash(self, hash);
    }

    fn flush_input(&mut self) {
        PageView::flush_input(self);
    }

    fn pump(&mut self, woken: bool) -> Vec<ViewEvent> {
        PageView::pump(self, woken)
    }

    fn next_wake(&self) -> Option<Instant> {
        PageView::next_wake(self)
    }

    fn window_event(&mut self, event: &WindowEvent<'_>) {
        PageView::window_event(self, event);
    }

    fn redraw(&mut self) {
        PageView::redraw(self);
    }

    fn close(&mut self) {
        PageView::close(self);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WebFailure {
    Missing,
    Broken(String),
}

impl WebFailure {
    #[must_use]
    pub(crate) fn at_start(&self) -> String {
        match self {
            WebFailure::Missing => text::WEBVIEW_MISSING_AT_START.to_string(),
            WebFailure::Broken(reason) => text::ui_failed(reason),
        }
    }

    #[must_use]
    pub(crate) fn on_page(&self) -> String {
        match self {
            WebFailure::Missing => text::WEBVIEW_MISSING_ON_PAGE.to_string(),
            WebFailure::Broken(reason) => text::page_failed(reason),
        }
    }
}

pub(crate) type BuildWeb<Web> = Box<dyn FnMut(&str, bool) -> Result<Web, WebFailure>>;

#[derive(Clone, Copy)]
pub(crate) struct Waits {
    pub(crate) idle: Duration,
    pub(crate) reveal: Duration,
}

struct Reveal {
    hash: String,
    at: Instant,
}

const MAX_TITLE: usize = 256;

#[derive(Default)]
struct Titles {
    pageframe: Option<String>,
    web: Option<String>,
    shown: Option<String>,
}

impl Titles {
    fn set(&mut self, from: Engine, title: &str) {
        let title: String = title.trim().chars().take(MAX_TITLE).collect();
        let title = (!title.is_empty()).then_some(title);
        match from {
            Engine::Pageframe => self.pageframe = title,
            Engine::Wry => self.web = title,
        }
    }

    fn take(&mut self, active: Engine) -> Option<String> {
        let wanted = match active {
            Engine::Pageframe => self.pageframe.as_ref(),
            Engine::Wry => self.web.as_ref(),
        }?;
        if self.shown.as_ref() == Some(wanted) {
            return None;
        }
        self.shown = Some(wanted.clone());
        self.shown.clone()
    }
}

pub(crate) struct Surfaces<Web, Page> {
    webview: Option<Web>,
    build_web: BuildWeb<Web>,
    pageframe: Option<Page>,
    active: Engine,
    hash: String,
    base: String,
    stale: bool,
    start_notices_taken: bool,
    web_has_reported: bool,
    waits: Waits,
    release_at: Option<Instant>,
    reveal: Option<Reveal>,
    problem: Option<WebFailure>,
    titles: Titles,
}

impl<Web: WebPane, Page: PagePane> Surfaces<Web, Page> {
    pub(crate) fn new(
        pageframe: Option<Page>,
        hash: &str,
        base: &str,
        build_web: BuildWeb<Web>,
        waits: Waits,
    ) -> Result<Self, String> {
        let active = if pageframe.is_some() {
            engine_for(hash)
        } else {
            Engine::Wry
        };
        let mut surfaces = Surfaces {
            webview: None,
            build_web,
            pageframe,
            active,
            hash: hash.to_string(),
            base: base.to_string(),
            stale: false,
            start_notices_taken: false,
            web_has_reported: false,
            waits,
            release_at: None,
            reveal: None,
            problem: None,
            titles: Titles::default(),
        };
        match (active, &mut surfaces.pageframe) {
            (Engine::Pageframe, Some(view)) => {
                if !view.show() {
                    surfaces.fallback("its GPU surface didn't resume");
                }
            }
            (Engine::Wry, _) | (Engine::Pageframe, None) => {
                let url = surfaces.web_url(hash);
                let webview = (surfaces.build_web)(&url, true).map_err(|failure| {
                    tracing::warn!("couldn't open the window surface: {failure:?}");
                    failure.at_start()
                })?;
                surfaces.webview = Some(webview);
            }
        }
        surfaces.start_notices_taken = true;
        match surfaces.problem.take() {
            Some(problem) => Err(problem.at_start()),
            None => Ok(surfaces),
        }
    }

    #[must_use]
    pub(crate) fn active(&self) -> Engine {
        self.active
    }

    #[must_use]
    pub(crate) fn is_blank(&self) -> bool {
        self.pageframe.is_none() && self.webview.is_none()
    }

    pub(crate) fn take_problem(&mut self) -> Option<String> {
        self.problem.take().map(|problem| problem.on_page())
    }

    fn web_url(&self, hash: &str) -> String {
        let url = engine_url(
            &format!("{}{hash}", self.base),
            Engine::Wry,
            self.pageframe.is_some(),
        );
        if self.start_notices_taken {
            without_notices(&url)
        } else {
            url
        }
    }

    fn build_hidden_webview(&mut self, url: &str) -> bool {
        match (self.build_web)(url, false) {
            Ok(webview) => {
                tracing::info!("WebView2 opened");
                self.webview = Some(webview);
                self.web_has_reported = false;
                self.titles.web = None;
                true
            }
            Err(problem) => {
                tracing::warn!("couldn't open the fallback window surface: {problem:?}");
                self.problem = Some(problem);
                false
            }
        }
    }

    fn set_busy(&mut self, busy: bool) {
        if let Some(view) = &mut self.pageframe {
            view.set_busy(busy);
        }
    }

    fn show_pageframe(&mut self, hash: &str) {
        self.active = Engine::Pageframe;
        hash.clone_into(&mut self.hash);
        let Some(view) = &mut self.pageframe else {
            return;
        };
        view.set_hash(hash);
        if !view.show() {
            self.fallback("its GPU surface didn't resume");
            return;
        }
        if let Some(webview) = &self.webview {
            webview.set_visible(false);
            webview.focus_parent();
            self.release_at = Some(Instant::now() + self.waits.idle);
        }
    }

    fn show_web(&mut self, hash: &str) {
        self.release_at = None;
        if self.reveal.is_some() {
            self.retarget(hash);
            return;
        }
        let Some(webview) = &self.webview else {
            self.start_reveal(hash);
            return;
        };
        if !self.web_has_reported {
            webview.load_url(&self.web_url(hash));
            self.await_page(hash);
            return;
        }
        webview.run_script(&set_hash_script(hash));
        self.switch_to_web(hash);
    }

    fn start_reveal(&mut self, hash: &str) {
        let url = self.web_url(hash);
        if !self.build_hidden_webview(&url) {
            if let Some(view) = &mut self.pageframe {
                view.set_hash(&self.hash);
            }
            return;
        }
        self.await_page(hash);
    }

    fn await_page(&mut self, hash: &str) {
        self.reveal = Some(Reveal {
            hash: hash.to_owned(),
            at: Instant::now() + self.waits.reveal,
        });
        self.set_busy(true);
    }

    fn retarget(&mut self, hash: &str) {
        let url = self.web_url(hash);
        let (Some(reveal), Some(webview)) = (&mut self.reveal, &self.webview) else {
            return;
        };
        if reveal.hash != hash {
            hash.clone_into(&mut reveal.hash);
            webview.load_url(&url);
        }
    }

    fn cancel_reveal(&mut self) {
        if self.reveal.take().is_some() {
            self.set_busy(false);
            self.release_at = Some(Instant::now() + self.waits.idle);
        }
    }

    fn switch_to_web(&mut self, hash: &str) {
        self.reveal = None;
        self.active = Engine::Wry;
        hash.clone_into(&mut self.hash);
        if let Some(view) = &mut self.pageframe {
            view.set_busy(false);
            view.hide();
        }
        if let Some(webview) = &self.webview {
            webview.set_visible(true);
            webview.focus();
        }
    }

    fn web_reported(&mut self, hash: &str) {
        if engine_for(hash) == Engine::Wry {
            self.switch_to_web(hash);
            return;
        }
        self.cancel_reveal();
        hash.clone_into(&mut self.hash);
        if let Some(view) = &mut self.pageframe {
            view.set_hash(hash);
        }
    }

    fn reveal_overdue(&mut self, now: Instant) {
        if let Some(reveal) = self.reveal.take_if(|reveal| reveal.at <= now) {
            tracing::warn!(
                "WebView2 didn't report {} in time, showing it anyway",
                reveal.hash
            );
            self.switch_to_web(&reveal.hash);
        }
    }

    pub(crate) fn page(&mut self, from: Engine, hash: &str) {
        if self.stale && from == Engine::Wry && engine_for(hash) == Engine::Pageframe {
            self.stale = false;
            if let Some(webview) = &self.webview {
                webview.load_url(&self.web_url(hash));
            }
            return;
        }
        if from == Engine::Wry {
            self.web_has_reported = true;
        }
        if self.pageframe.is_none() {
            return;
        }
        if from == Engine::Wry && self.reveal.is_some() {
            self.web_reported(hash);
            return;
        }
        if from != self.active {
            return;
        }
        match next_engine(self.active, from, hash) {
            Some(Switch {
                to: Engine::Pageframe,
            }) => self.show_pageframe(hash),
            Some(Switch { to: Engine::Wry }) => self.show_web(hash),
            None => {
                self.cancel_reveal();
                hash.clone_into(&mut self.hash);
            }
        }
    }

    fn fallback(&mut self, reason: &str) {
        tracing::warn!("Pageframe stopped working, using WebView2: {reason}");
        self.set_busy(false);
        self.reveal = None;
        self.pageframe = None;
        self.titles.pageframe = None;
        self.release_at = None;
        if self.active == Engine::Wry {
            self.stale = true;
            return;
        }
        self.active = Engine::Wry;
        let url = self.web_url(&self.hash);
        let reload = self.webview.is_some();
        if !reload && !self.build_hidden_webview(&url) {
            return;
        }
        if let Some(webview) = &self.webview {
            if reload {
                webview.load_url(&url);
            }
            webview.set_visible(true);
            webview.focus();
        }
    }

    fn release_idle_webview(&mut self, now: Instant) {
        if self.release_at.is_none_or(|at| at > now) {
            return;
        }
        self.release_at = None;
        if self.active == Engine::Pageframe
            && self.pageframe.is_some()
            && self.webview.take().is_some()
        {
            self.titles.web = None;
            tracing::info!("WebView2 closed after sitting idle");
        }
    }

    pub(crate) fn title(&mut self, from: Engine, title: &str) {
        self.titles.set(from, title);
    }

    pub(crate) fn take_title(&mut self) -> Option<String> {
        self.titles.take(self.active)
    }

    pub(crate) fn pump(&mut self, woken: bool, now: Instant) {
        self.release_idle_webview(now);
        self.reveal_overdue(now);
        let Some(view) = &mut self.pageframe else {
            return;
        };
        let mut failed = None;
        let mut page = None;
        for event in view.pump(woken) {
            match event {
                ViewEvent::Blocked(url) => open_in_browser(url.as_str()),
                ViewEvent::Failed(reason) => failed = Some(reason),
                ViewEvent::Page(hash) => page = Some(hash),
                ViewEvent::Title(title) => self.titles.set(Engine::Pageframe, &title),
            }
        }
        if let Some(hash) = page {
            self.page(Engine::Pageframe, &hash);
        }
        if let Some(reason) = failed {
            self.fallback(&reason);
        }
    }

    #[must_use]
    pub(crate) fn next_wake(&self) -> Option<Instant> {
        let view = self.pageframe.as_ref().and_then(PagePane::next_wake);
        let reveal = self.reveal.as_ref().map(|reveal| reveal.at);
        [view, self.release_at, reveal].into_iter().flatten().min()
    }

    pub(crate) fn window_event(&mut self, event: &WindowEvent<'_>) {
        if let Some(view) = self.pageframe.as_mut() {
            view.window_event(event);
        }
    }

    pub(crate) fn flush_input(&mut self) {
        if let Some(view) = self.pageframe.as_mut() {
            view.flush_input();
        }
    }

    pub(crate) fn redraw(&mut self) {
        if let Some(view) = &mut self.pageframe {
            view.redraw();
        }
    }

    pub(crate) fn close(mut self) {
        if let Some(view) = &mut self.pageframe {
            view.close();
        }
    }
}

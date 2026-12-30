use axum::{
    Router,
    handler::Handler,
    http::Method,
    routing::{get, post},
};

use crate::{modules::Module, state::AppState};

/// What `gate` must know about an address.
#[derive(Debug, Clone)]
pub struct RouteInfo {
    pub path: &'static str,
    pub methods: Vec<Method>,
    /// Set when the page belongs to a module: it answers 404 while the module is off.
    pub module: Option<Module>,
    pub admin_only: bool,
    /// A file or a technical answer: no session, no settings read.
    pub plain: bool,
}

/// A group of routes with the same access rules. Being the only way to add a route, it always
/// knows them all: the rules and the tests need no list to keep up to date.
pub struct RouteSet {
    router: Router<AppState>,
    infos: Vec<RouteInfo>,
    module: Option<Module>,
    admin_only: bool,
    plain: bool,
}

impl RouteSet {
    fn new(module: Option<Module>, admin_only: bool, plain: bool) -> Self {
        Self {
            router: Router::new(),
            infos: Vec::new(),
            module,
            admin_only,
            plain,
        }
    }

    pub fn plain() -> Self {
        Self::new(None, false, true)
    }

    pub fn pages() -> Self {
        Self::new(None, false, false)
    }

    pub fn admin() -> Self {
        Self::new(None, true, false)
    }

    pub fn module(module: Module) -> Self {
        Self::new(Some(module), false, false)
    }

    #[must_use]
    pub fn get<H, T>(mut self, path: &'static str, handler: H) -> Self
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        self.record(path, Method::GET);
        self.router = self.router.route(path, get(handler));
        self
    }

    #[must_use]
    pub fn post<H, T>(mut self, path: &'static str, handler: H) -> Self
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        self.record(path, Method::POST);
        self.router = self.router.route(path, post(handler));
        self
    }

    fn record(&mut self, path: &'static str, method: Method) {
        if let Some(info) = self.infos.iter_mut().find(|info| info.path == path) {
            info.methods.push(method);
            return;
        }
        self.infos.push(RouteInfo {
            path,
            methods: vec![method],
            module: self.module,
            admin_only: self.admin_only,
            plain: self.plain,
        });
    }

    /// Adds the routes of `other`, which keep their own rules.
    #[must_use]
    pub fn merge(mut self, other: Self) -> Self {
        self.router = self.router.merge(other.router);
        self.infos.extend(other.infos);
        self
    }

    pub fn infos(&self) -> &[RouteInfo] {
        &self.infos
    }

    pub fn into_parts(self) -> (Router<AppState>, Vec<RouteInfo>) {
        (self.router, self.infos)
    }
}

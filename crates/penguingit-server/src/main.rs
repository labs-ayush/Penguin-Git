use std::net::SocketAddr;
use std::sync::Arc;

use axum::{routing::get, Router};
use tower_http::cors::{Any, CorsLayer};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

mod auth;
mod db;
mod error;
mod models;
mod routes;

pub struct AppState {
    pub db: sqlx::PgPool,
    pub rate_limiter: auth::RateLimiter,
}

/// Builds the HTTP API.
///
/// Path parameters use axum 0.8's `{name}` syntax. The 0.7 `:name` form the
/// routes were written in makes axum 0.8 panic as the router is built, so the
/// server could not start at all. Repository names like `org/repo` hold a
/// slash, so that route ends in a wildcard that takes the rest of the path.
fn app(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        .route("/health", get(|| async { "OK" }))
        .route(
            "/api/auth/register",
            axum::routing::post(routes::auth::register),
        )
        .route(
            "/api/auth/login",
            axum::routing::post(routes::auth::login).layer(axum::middleware::from_fn_with_state(
                state.clone(),
                auth::rate_limit_middleware,
            )),
        )
        .route(
            "/api/auth/logout",
            axum::routing::post(routes::auth::logout),
        )
        .route(
            "/api/patches",
            axum::routing::post(routes::patches::create_patch).get(routes::patches::list_patches),
        )
        .route(
            "/api/patches/{id}",
            axum::routing::get(routes::patches::get_patch),
        )
        .route(
            "/api/patches/{id}/comments",
            axum::routing::post(routes::patches::add_comment).get(routes::patches::list_comments),
        )
        .route(
            "/api/workspaces",
            axum::routing::post(routes::workspaces::create_workspace)
                .get(routes::workspaces::list_workspaces),
        )
        .route(
            "/api/workspaces/{id}",
            axum::routing::get(routes::workspaces::get_workspace),
        )
        .route(
            "/api/workspaces/{id}/members",
            axum::routing::post(routes::workspaces::add_member),
        )
        .route(
            "/api/workspaces/{id}/members/{user_id}",
            axum::routing::delete(routes::workspaces::remove_member),
        )
        .route(
            "/api/workspaces/{id}/repos",
            axum::routing::post(routes::workspaces::add_repo),
        )
        .route(
            "/api/workspaces/{id}/repos/{*repo_name}",
            axum::routing::delete(routes::workspaces::remove_repo),
        )
        .layer(cors)
        .with_state(state)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new(
            std::env::var("RUST_LOG").unwrap_or_else(|_| "penguingit_server=info".into()),
        ))
        .with(tracing_subscriber::fmt::layer())
        .init();

    let db_url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@localhost:5432/penguingit".into());

    tracing::info!("Connecting to database...");
    let pool = db::create_pool(&db_url).await?;

    tracing::info!("Running database migrations...");
    db::run_migrations(&pool).await?;

    let state = Arc::new(AppState {
        db: pool,
        rate_limiter: auth::RateLimiter::new(5, std::time::Duration::from_secs(10)),
    });

    // Clear out expired login tokens now and then, so the table doesn't
    // keep every token ever issued.
    let purge_db = state.db.clone();
    tokio::spawn(async move {
        let mut every_hour = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
        loop {
            every_hour.tick().await;
            match auth::purge_expired_tokens(&purge_db).await {
                Ok(0) => {}
                Ok(removed) => tracing::info!("Removed {removed} expired login tokens"),
                Err(e) => tracing::warn!("Couldn't remove expired login tokens: {e}"),
            }
        }
    });

    let app = app(state);

    let port: u16 = std::env::var("PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse()?;

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    tracing::info!("PenguinGit Cloud Server listening on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    // The login rate limit is kept per client address, which the handlers can
    // only read when the server records it for each connection. Without
    // this, every client shared one limit as "unknown".
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Method, Request, StatusCode},
    };
    use tower::Service;

    fn test_state() -> Arc<AppState> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://postgres:postgres@localhost:5432/unused")
            .expect("a lazy pool never connects");
        Arc::new(AppState {
            db: pool,
            rate_limiter: auth::RateLimiter::new(5, std::time::Duration::from_secs(10)),
        })
    }

    async fn status_of(method: Method, uri: &str) -> StatusCode {
        let mut router = app(test_state());
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        router.call(request).await.unwrap().status()
    }

    #[tokio::test]
    async fn every_route_with_a_parameter_is_reachable() {
        let id = uuid::Uuid::new_v4();
        let other = uuid::Uuid::new_v4();
        for (method, uri) in [
            (Method::GET, format!("/api/patches/{id}")),
            (Method::GET, format!("/api/patches/{id}/comments")),
            (Method::GET, format!("/api/workspaces/{id}")),
            (Method::POST, format!("/api/workspaces/{id}/members")),
            (
                Method::DELETE,
                format!("/api/workspaces/{id}/members/{other}"),
            ),
            (Method::POST, format!("/api/workspaces/{id}/repos")),
            (
                Method::DELETE,
                format!("/api/workspaces/{id}/repos/penguin-git"),
            ),
        ] {
            // No token, so a matched route refuses with 401 before touching
            // the database. An unmatched one would answer 404.
            assert_eq!(
                status_of(method.clone(), &uri).await,
                StatusCode::UNAUTHORIZED,
                "{method} {uri}"
            );
        }
    }

    #[tokio::test]
    async fn removing_a_repo_whose_name_holds_a_slash_reaches_the_handler() {
        let id = uuid::Uuid::new_v4();
        let uri = format!("/api/workspaces/{id}/repos/labs-ayush/penguin-git");
        assert_eq!(
            status_of(Method::DELETE, &uri).await,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn answers_browser_preflight_requests() {
        let mut router = app(test_state());
        let request = Request::builder()
            .method(Method::OPTIONS)
            .uri("/api/workspaces")
            .header("origin", "http://localhost:1420")
            .header("access-control-request-method", "POST")
            .header(
                "access-control-request-headers",
                "authorization, content-type",
            )
            .body(Body::empty())
            .unwrap();
        let response = router.call(request).await.unwrap();

        assert!(response.status().is_success());
        let headers = response.headers();
        assert_eq!(headers["access-control-allow-origin"], "*");
        assert!(headers.contains_key("access-control-allow-methods"));
        assert!(headers.contains_key("access-control-allow-headers"));
    }
}

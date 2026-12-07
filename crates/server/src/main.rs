use alting_server::db::init_db;
use alting_server::storage::{BlobStore, S3Config};
use alting_server::{build_router, AppState};
use clap::Parser;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(name = "alting-server", about = "Alting single-binary chat server")]
struct Args {
    #[arg(long, env = "ALTING_BIND", default_value = "127.0.0.1:8080")]
    bind: SocketAddr,

    #[arg(long, env = "ALTING_DB", default_value = "alting.db")]
    db: String,

    #[arg(long, env = "ALTING_STORAGE_BACKEND", default_value = "local")]
    storage_backend: String,

    #[arg(long, env = "ALTING_UPLOADS_DIR")]
    uploads_dir: Option<PathBuf>,

    #[arg(long, env = "ALTING_RELEASES_DIR")]
    releases_dir: Option<PathBuf>,

    #[arg(long, env = "ALTING_MAX_UPLOAD_MB", default_value_t = 50)]
    max_upload_mb: usize,

    #[arg(long, env = "ALTING_S3_BUCKET")]
    s3_bucket: Option<String>,

    #[arg(long, env = "ALTING_S3_REGION", default_value = "us-east-1")]
    s3_region: String,

    #[arg(long, env = "ALTING_S3_ENDPOINT")]
    s3_endpoint: Option<String>,

    #[arg(long, env = "ALTING_S3_ACCESS_KEY")]
    s3_access_key: Option<String>,

    #[arg(long, env = "ALTING_S3_SECRET_KEY")]
    s3_secret_key: Option<String>,

    #[arg(long, env = "ALTING_S3_PREFIX", default_value = "alting/")]
    s3_prefix: String,

    #[arg(long, env = "ALTING_S3_PATH_STYLE", default_value_t = false)]
    s3_path_style: bool,
}

fn default_sibling_dir(db: &str, folder: &str) -> PathBuf {
    if db.starts_with("sqlite:") {
        return PathBuf::from(format!("./{folder}"));
    }
    match Path::new(db).parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(folder),
        _ => PathBuf::from(format!("./{folder}")),
    }
}

fn build_blob_store(args: &Args) -> Result<Arc<BlobStore>, Box<dyn std::error::Error>> {
    match args.storage_backend.trim().to_ascii_lowercase().as_str() {
        "local" => {
            let root = args
                .uploads_dir
                .clone()
                .unwrap_or_else(|| default_sibling_dir(&args.db, "uploads"));
            std::fs::create_dir_all(&root)?;
            Ok(Arc::new(BlobStore::local(root)))
        }
        "s3" => {
            let bucket = args
                .s3_bucket
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("--s3-bucket (or ALTING_S3_BUCKET) is required when --storage-backend=s3")?
                .to_string();
            let access_key = args
                .s3_access_key
                .clone()
                .or_else(|| std::env::var("AWS_ACCESS_KEY_ID").ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or("--s3-access-key (or ALTING_S3_ACCESS_KEY / AWS_ACCESS_KEY_ID) is required when --storage-backend=s3")?;
            let secret_key = args
                .s3_secret_key
                .clone()
                .or_else(|| std::env::var("AWS_SECRET_ACCESS_KEY").ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or("--s3-secret-key (or ALTING_S3_SECRET_KEY / AWS_SECRET_ACCESS_KEY) is required when --storage-backend=s3")?;
            let path_style = args.s3_path_style || args.s3_endpoint.is_some();

            let store = BlobStore::s3(
                S3Config {
                    bucket,
                    region: args.s3_region.clone(),
                    endpoint: args.s3_endpoint.clone(),
                    access_key,
                    secret_key,
                    prefix: args.s3_prefix.clone(),
                    path_style,
                },
                reqwest::Client::new(),
            )?;
            Ok(Arc::new(store))
        }
        other => Err(format!(
            "unsupported --storage-backend '{other}': expected 'local' or 's3'"
        )
        .into()),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("alting_server=info,tower_http=info")),
        )
        .init();

    let args = Args::parse();
    let storage = build_blob_store(&args)?;
    let max_upload_bytes = args.max_upload_mb.max(1).saturating_mul(1024 * 1024);
    let releases_dir = args
        .releases_dir
        .clone()
        .unwrap_or_else(|| default_sibling_dir(&args.db, "releases"));

    let pool = init_db(&args.db).await?;
    let state = AppState::with_storage_and_releases(
        pool,
        Arc::clone(&storage),
        max_upload_bytes,
        releases_dir.clone(),
    );
    alting_server::release_check::spawn(state.clone());
    let app = build_router(state);

    let listener = tokio::net::TcpListener::bind(args.bind).await?;
    tracing::info!(
        addr = %args.bind,
        db = %args.db,
        storage_backend = %storage.backend_kind().as_str(),
        releases_dir = %releases_dir.display(),
        max_upload_bytes,
        "alting-server listening"
    );
    axum::serve(listener, app).await?;
    Ok(())
}

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use http_body_util::Full;
use hyper::{body::{Bytes, Incoming}, service::service_fn, Request, Response};
use hyper_util::{rt::{TokioExecutor, TokioIo}, server::conn::auto};
use once_cell::sync::Lazy;
use tokio::net::TcpListener;
use lib_wordle::wordle_tree::{WordleTree, tree_player};
use lib_wordle::{check, word::Word};

static ANSWERS: &str = std::include_str!("../../data/2315/answers.txt");
static NORMAL: &str = std::include_str!("../../data/2315/valid-normal.txt");
static VALID: &str = std::include_str!("../../data/2315/valid.txt");
static STRATEGY: &str = std::include_str!("../../data/v13.txt");
static INDEX: &str = std::include_str!("../index.html");

struct AppState {
    answers: Vec<Word>,
    normal: Vec<Word>,
    valid: Vec<Word>,
}

impl AppState {
    fn new() -> AppState {
        let answers = Word::parse_lines(ANSWERS);
        let normal = Word::parse_lines(NORMAL);
        let valid = Word::parse_lines(VALID);
        AppState { answers, normal, valid }
    }
}

static APP_STATE: Lazy<AppState> = Lazy::new(|| { AppState::new() });

async fn assess(req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    if let Some(query) = req.uri().query() {
        let params = form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect::<HashMap<String, String>>();
        
        let guesses = params.get("g").as_ref().map(|g| g.as_str());

        match assess_inner(guesses, &APP_STATE.valid, &APP_STATE.answers, &APP_STATE.normal) {
            Ok(result) => {
                return Ok(Response::builder()
                    .header("Content-Type", "text/plain; charset=utf-8")
                    .body(result.into())
                    .unwrap()
                );
            },
            Err(e) => {
                return Ok(Response::builder()
                    .status(400)
                    .body(e.into())
                    .unwrap()
                );
            }
        }
    }

    Ok(Response::builder()
        .status(400)
        .body("Must pass 'g' with Wordle guesses".into())
        .unwrap()
    )
}

fn assess_inner(guesses: Option<&str>, valid: &Vec<Word>, answers: &Vec<Word>, words: &Vec<Word>) -> Result<String, String> {
    let simulate_game_count = 10000;

    let tree = WordleTree::parse(STRATEGY.lines())?;
    let player = tree_player::TreePlayer::new(&tree);

    return check::assess_and_simulate(guesses, valid, answers, words, simulate_game_count, player);
}

async fn index(_req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    // Return embedded index.html
    Ok(Response::builder()
        .header("Content-Type", "text/html; charset=utf-8")
        .body(INDEX.into())
        .unwrap()
    )

    // Read and Return index.html (development)
    // match std::fs::read_to_string("./src/index.html") {
    //     Ok(index) => {
    //         Ok(Response::builder()
    //             .header("Content-Type", "text/html; charset=utf-8")
    //             .body(index.into())
    //             .unwrap()
    //         )
    //     },
    //     Err(e) => {
    //         eprintln!("Error reading index.html: {}", e);
    //         Ok(Response::builder()
    //             .status(500)
    //             .body("Internal Server Error".into())
    //             .unwrap()
    //         )
    //     }
    // }
}

async fn route(req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    match req.uri().path() {
        "/" => index(req).await,
        "/assess" => assess(req).await,
        _ => Ok(Response::builder()
            .status(404)
            .body("Not Found".into())
            .unwrap()
        )
    }
}

#[tokio::main]
async fn main() {
    let addr = SocketAddr::from(([0, 0, 0, 0], 8080));
    println!("Starting on {addr:?}...");

    let listener = TcpListener::bind(addr).await.unwrap();

    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                // Pause, so this doesn't spin if we're out of file handles
                eprintln!("Server Error: {}", e);
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            }
        };

        tokio::spawn(async move {
            // Errors here are only for one connection (ex: the browser disconnected)
            let _ = auto::Builder::new(TokioExecutor::new())
                .serve_connection(TokioIo::new(stream), service_fn(route))
                .await;
        });
    }
}

async fn _shutdown_signal() {
    tokio::signal::ctrl_c().await.unwrap()
}
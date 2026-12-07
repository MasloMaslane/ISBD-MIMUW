use std::env;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use proj3::batch::Column;
use proj3::executor::{self, Output};
use proj3::metastore::{Metastore, parse_type};
use proj3::planner::{self, Problem, QueryDef};

struct Query {
    id: String,
    status: &'static str,
    def: QueryDef,
    output: Option<Output>,
    problems: Vec<Problem>,
}

struct Db {
    meta: Mutex<Metastore>,
    queries: Mutex<Vec<Query>>,
    start: Instant,
}

type St = State<Arc<Db>>;

fn error(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "message": msg }))).into_response()
}

fn problems(p: Vec<Problem>) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "problems": p }))).into_response()
}

fn bad_request(e: impl ToString) -> Response {
    problems(vec![Problem::new(e.to_string())])
}

async fn system_info(State(db): St) -> Json<Value> {
    Json(json!({
        "interfaceVersion": "1.0.1",
        "version": env!("CARGO_PKG_VERSION"),
        "author": "Mateusz Masiarz",
        "uptime": db.start.elapsed().as_secs(),
    }))
}

async fn get_tables(State(db): St) -> Json<Value> {
    let meta = db.meta.lock().unwrap();
    let tables: Vec<Value> = meta
        .tables
        .iter()
        .map(|t| json!({ "tableId": t.id, "name": t.name }))
        .collect();
    Json(json!(tables))
}

async fn get_table(State(db): St, Path(id): Path<String>) -> Response {
    let meta = db.meta.lock().unwrap();
    let Some(t) = meta.get(&id) else {
        return error(StatusCode::NOT_FOUND, "table not found");
    };
    let columns: Vec<Value> = t
        .columns
        .iter()
        .map(|(n, t)| json!({ "name": n, "type": t }))
        .collect();
    Json(json!({ "name": t.name, "columns": columns })).into_response()
}

async fn delete_table(State(db): St, Path(id): Path<String>) -> Response {
    match db.meta.lock().unwrap().delete(&id) {
        Ok(true) => StatusCode::OK.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "table not found"),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[derive(Deserialize)]
struct ColumnReq {
    name: String,
    #[serde(rename = "type")]
    typ: String,
}

#[derive(Deserialize)]
struct TableReq {
    name: String,
    columns: Vec<ColumnReq>,
}

async fn create_table(State(db): St, body: Bytes) -> Response {
    let req: TableReq = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => return bad_request(e),
    };
    let mut meta = db.meta.lock().unwrap();
    let mut p = Vec::new();
    let ctx = |e: &str, c: &str| Problem {
        error: e.to_string(),
        context: Some(c.to_string()),
    };
    if req.name.is_empty() {
        p.push(Problem::new("table name is empty".to_string()));
    }
    if meta.by_name(&req.name).is_some() {
        p.push(ctx("table already exists", &req.name));
    }
    if req.columns.is_empty() {
        p.push(Problem::new("table has no columns".to_string()));
    }
    for (i, c) in req.columns.iter().enumerate() {
        if c.name.is_empty() {
            p.push(Problem::new("column name is empty".to_string()));
        }
        if req.columns[..i].iter().any(|d| d.name == c.name) {
            p.push(ctx("duplicate column name", &c.name));
        }
        if parse_type(&c.typ).is_none() {
            p.push(ctx(&format!("unknown type {}", c.typ), &c.name));
        }
    }
    if !p.is_empty() {
        return problems(p);
    }
    let columns = req.columns.into_iter().map(|c| (c.name, c.typ)).collect();
    match meta.create(req.name, columns) {
        Ok(id) => Json(id).into_response(),
        Err(e) => error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn get_queries(State(db): St) -> Json<Value> {
    let qs = db.queries.lock().unwrap();
    let list: Vec<Value> = qs
        .iter()
        .map(|q| json!({ "queryId": q.id, "status": q.status }))
        .collect();
    Json(json!(list))
}

async fn get_query(State(db): St, Path(id): Path<String>) -> Response {
    let qs = db.queries.lock().unwrap();
    let Some(q) = qs.iter().find(|q| q.id == id) else {
        return error(StatusCode::NOT_FOUND, "query not found");
    };
    Json(json!({
        "queryId": q.id,
        "status": q.status,
        "isResultAvailable": q.output.is_some(),
        "queryDefinition": q.def,
    }))
    .into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueryReq {
    query_definition: QueryDef,
}

async fn submit_query(State(db): St, body: Bytes) -> Response {
    let req: QueryReq = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => return bad_request(e),
    };
    let id = uuid::Uuid::new_v4().to_string();
    db.queries.lock().unwrap().push(Query {
        id: id.clone(),
        status: "CREATED",
        def: req.query_definition.clone(),
        output: None,
        problems: Vec::new(),
    });
    let (db2, id2) = (db.clone(), id.clone());
    tokio::task::spawn_blocking(move || run_query(&db2, &id2, req.query_definition));
    Json(id).into_response()
}

fn set_status(
    db: &Db,
    id: &str,
    status: &'static str,
    output: Option<Output>,
    problems: Vec<Problem>,
) {
    let mut qs = db.queries.lock().unwrap();
    let q = qs.iter_mut().find(|q| q.id == id).unwrap();
    q.status = status;
    q.output = output;
    q.problems = problems;
}

fn run_query(db: &Db, id: &str, def: QueryDef) {
    set_status(db, id, "PLANNING", None, Vec::new());
    let plan = planner::plan(&def, &db.meta.lock().unwrap());
    let plan = match plan {
        Ok(p) => p,
        Err(p) => return set_status(db, id, "FAILED", None, p),
    };
    set_status(db, id, "RUNNING", None, Vec::new());
    match executor::execute(plan, &db.meta) {
        Ok(out) => set_status(db, id, "COMPLETED", out, Vec::new()),
        Err(e) => set_status(db, id, "FAILED", None, vec![Problem::new(e)]),
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ResultReq {
    row_limit: Option<usize>,
    flush_result: Option<bool>,
}

fn result_json(out: &Output, limit: usize) -> Value {
    let rows = out
        .batches
        .iter()
        .map(|b| b.num_rows())
        .sum::<usize>()
        .min(limit);
    let mut columns = Vec::new();
    for (i, _) in out.schema.columns.iter().enumerate() {
        let mut vals = Vec::new();
        for b in &out.batches {
            match &b.columns[i] {
                Column::Int64(v) => vals.extend(v.iter().map(|x| json!(x))),
                Column::Varchar(s) => {
                    vals.extend((0..s.len()).map(|j| json!(String::from_utf8_lossy(s.get(j)))))
                }
                Column::Bool(_) => unreachable!(),
            }
            if vals.len() >= rows {
                break;
            }
        }
        vals.truncate(rows);
        columns.push(Value::Array(vals));
    }
    json!([{ "rowCount": rows, "columns": columns }])
}

async fn get_result(State(db): St, Path(id): Path<String>, body: Bytes) -> Response {
    let req: ResultReq = if body.is_empty() {
        ResultReq::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(r) => r,
            Err(e) => return error(StatusCode::BAD_REQUEST, &e.to_string()),
        }
    };
    let mut qs = db.queries.lock().unwrap();
    let Some(q) = qs.iter_mut().find(|q| q.id == id) else {
        return error(StatusCode::NOT_FOUND, "query not found");
    };
    let Some(out) = &q.output else {
        return error(StatusCode::BAD_REQUEST, "result is not available");
    };
    let res = result_json(out, req.row_limit.unwrap_or(usize::MAX));
    if req.flush_result == Some(true) {
        q.output = None;
    }
    Json(res).into_response()
}

async fn get_error(State(db): St, Path(id): Path<String>) -> Response {
    let qs = db.queries.lock().unwrap();
    let Some(q) = qs.iter().find(|q| q.id == id) else {
        return error(StatusCode::NOT_FOUND, "query not found");
    };
    if q.status != "FAILED" {
        return error(StatusCode::BAD_REQUEST, "query did not fail");
    }
    Json(json!({ "problems": q.problems })).into_response()
}

#[tokio::main]
async fn main() {
    let dir = PathBuf::from(env::var("DB_DIR").unwrap_or("db".to_string()));
    let port = env::var("PORT").unwrap_or("8080".to_string());
    let meta = Metastore::open(&dir).expect("cannot open metastore");
    let db = Arc::new(Db {
        meta: Mutex::new(meta),
        queries: Mutex::new(Vec::new()),
        start: Instant::now(),
    });

    let app = Router::new()
        .route("/system/info", get(system_info))
        .route("/tables", get(get_tables))
        .route("/table", put(create_table))
        .route("/table/{id}", get(get_table).delete(delete_table))
        .route("/queries", get(get_queries))
        .route("/query", post(submit_query))
        .route("/query/{id}", get(get_query))
        .route("/result/{id}", get(get_result))
        .route("/error/{id}", get(get_error))
        .with_state(db);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{}", port))
        .await
        .unwrap();
    println!("listening on port {}, data in {}", port, dir.display());
    axum::serve(listener, app).await.unwrap();
}

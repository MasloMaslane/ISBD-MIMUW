use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::batch::Schema;
use crate::metastore::Metastore;
use crate::reader::Reader;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyQuery {
    pub source_filepath: String,
    pub destination_table_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination_columns: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub does_csv_contain_header: Option<bool>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectQuery {
    pub table_name: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum QueryDef {
    Copy(CopyQuery),
    Select(SelectQuery),
}

#[derive(Clone, Serialize)]
pub struct Problem {
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}

impl Problem {
    pub fn new(error: String) -> Problem {
        Problem {
            error,
            context: None,
        }
    }
}

pub enum Plan {
    Copy {
        table_id: String,
        schema: Arc<Schema>,
        src: String,
        header: bool,
        mapping: Vec<usize>, // csv field i -> column mapping[i]
        strict: bool,
        file: String,
        out: String,
    },
    // files opened already here, DELETE can unlink them
    Select {
        schema: Arc<Schema>,
        readers: Vec<Reader>,
    },
}

pub fn plan(def: &QueryDef, meta: &Metastore) -> Result<Plan, Vec<Problem>> {
    match def {
        QueryDef::Copy(q) => plan_copy(q, meta),
        QueryDef::Select(q) => plan_select(q, meta),
    }
}

fn no_table(name: &str) -> Vec<Problem> {
    vec![Problem {
        error: "table does not exist".to_string(),
        context: Some(name.to_string()),
    }]
}

fn plan_copy(q: &CopyQuery, meta: &Metastore) -> Result<Plan, Vec<Problem>> {
    let table = meta
        .by_name(&q.destination_table_name)
        .ok_or_else(|| no_table(&q.destination_table_name))?;
    let schema = table.schema();
    let n = schema.columns.len();

    let mapping = match &q.destination_columns {
        None => (0..n).collect(),
        Some(cols) => {
            let mut problems = Vec::new();
            let mut mapping = Vec::new();
            for c in cols {
                match schema.columns.iter().position(|(name, _)| name == c) {
                    Some(i) if mapping.contains(&i) => {
                        problems.push(problem("column given twice", c))
                    }
                    Some(i) => mapping.push(i),
                    None => problems.push(problem("no such column in table", c)),
                }
            }
            for (name, _) in &schema.columns {
                if !cols.contains(name) {
                    problems.push(problem("column missing in destinationColumns", name));
                }
            }
            if !problems.is_empty() {
                return Err(problems);
            }
            mapping
        }
    };

    let file = format!("{}.isbd", uuid::Uuid::new_v4());
    let out = meta.data_path(&file).to_string_lossy().to_string();
    Ok(Plan::Copy {
        table_id: table.id.clone(),
        schema: Arc::new(schema),
        src: q.source_filepath.clone(),
        header: q.does_csv_contain_header.unwrap_or(false),
        mapping,
        strict: q.destination_columns.is_none(),
        file,
        out,
    })
}

fn plan_select(q: &SelectQuery, meta: &Metastore) -> Result<Plan, Vec<Problem>> {
    let table = meta
        .by_name(&q.table_name)
        .ok_or_else(|| no_table(&q.table_name))?;
    let mut readers = Vec::new();
    for f in &table.files {
        let path = meta.data_path(f);
        let r =
            Reader::open(&path.to_string_lossy()).map_err(|e| vec![problem(&e.to_string(), f)])?;
        readers.push(r);
    }
    Ok(Plan::Select {
        schema: Arc::new(table.schema()),
        readers,
    })
}

fn problem(error: &str, context: &str) -> Problem {
    Problem {
        error: error.to_string(),
        context: Some(context.to_string()),
    }
}

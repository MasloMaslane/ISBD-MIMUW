use std::fs::{self, File};
use std::sync::{Arc, Mutex};

use crate::batch::{BATCH_SIZE, Batch, Column, Schema};
use crate::metastore::Metastore;
use crate::planner::Plan;
use crate::writer::Writer;

pub struct Output {
    pub schema: Arc<Schema>,
    pub batches: Vec<Batch>,
}

pub fn execute(plan: Plan, meta: &Mutex<Metastore>) -> Result<Option<Output>, String> {
    match plan {
        Plan::Copy {
            table_id,
            schema,
            src,
            header,
            mapping,
            strict,
            file,
            out,
        } => {
            if let Err(e) = write_csv(schema, &src, header, &mapping, strict, &out) {
                let _ = fs::remove_file(&out);
                return Err(e);
            }
            // from now on next SELECTs see the new rows
            if !meta
                .lock()
                .unwrap()
                .add_file(&table_id, file)
                .map_err(|e| e.to_string())?
            {
                let _ = fs::remove_file(&out);
                return Err("table was deleted during COPY".to_string());
            }
            Ok(None)
        }
        Plan::Select { schema, readers } => {
            let mut batches = Vec::new();
            for r in readers {
                for b in r {
                    batches.push(b.map_err(|e| e.to_string())?);
                }
            }
            Ok(Some(Output { schema, batches }))
        }
    }
}

fn write_csv(
    schema: Arc<Schema>,
    src: &str,
    header: bool,
    mapping: &[usize],
    strict: bool,
    out: &str,
) -> Result<(), String> {
    let f = File::open(src).map_err(|e| format!("cannot open {}: {}", src, e))?;
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(header)
        .flexible(true)
        .from_reader(f);
    let mut writer = Writer::create(out, (*schema).clone()).map_err(|e| e.to_string())?;
    let mut batch = Batch::new(schema.clone());

    for rec in rdr.records() {
        let rec = rec.map_err(|e| format!("bad CSV: {}", e))?;
        let line = rec.position().map_or(0, |p| p.line());
        if rec.len() < mapping.len() || (strict && rec.len() != mapping.len()) {
            return Err(format!(
                "line {}: expected {} fields, got {}",
                line,
                mapping.len(),
                rec.len()
            ));
        }
        for (i, &c) in mapping.iter().enumerate() {
            match &mut batch.columns[c] {
                Column::Int64(v) => {
                    let x = rec[i]
                        .trim()
                        .parse()
                        .map_err(|_| format!("line {}: '{}' is not INT64", line, &rec[i]))?;
                    v.push(x);
                }
                Column::Varchar(s) => s.push(rec[i].as_bytes()),
                Column::Bool(_) => unreachable!(),
            }
        }
        if batch.num_rows() == BATCH_SIZE {
            writer.write_batch(&batch).map_err(|e| e.to_string())?;
            batch = Batch::new(schema.clone());
        }
    }
    writer.write_batch(&batch).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())
}

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::batch::{ColumnType, Schema};

#[derive(Clone, Serialize, Deserialize)]
pub struct Table {
    pub id: String,
    pub name: String,
    pub columns: Vec<(String, String)>,
    pub files: Vec<String>,
}

impl Table {
    pub fn schema(&self) -> Schema {
        let columns = self
            .columns
            .iter()
            .map(|(n, t)| (n.clone(), parse_type(t).unwrap()))
            .collect();
        Schema { columns }
    }
}

pub fn parse_type(t: &str) -> Option<ColumnType> {
    match t {
        "INT64" => Some(ColumnType::Int64),
        "VARCHAR" => Some(ColumnType::Varchar),
        _ => None,
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct Metastore {
    pub tables: Vec<Table>,
    #[serde(skip)]
    dir: PathBuf,
}

impl Metastore {
    pub fn open(dir: &Path) -> io::Result<Metastore> {
        fs::create_dir_all(dir.join("data"))?;
        let path = dir.join("meta.json");
        let mut meta = if path.exists() {
            serde_json::from_slice(&fs::read(&path)?)?
        } else {
            Metastore::default()
        };
        meta.dir = dir.to_path_buf();

        // leftovers from deleted tables / failed COPY
        let used: HashSet<&String> = meta.tables.iter().flat_map(|t| &t.files).collect();
        for entry in fs::read_dir(dir.join("data"))? {
            let entry = entry?;
            if !used.contains(&entry.file_name().to_string_lossy().to_string()) {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(meta)
    }

    // tmp + rename, so meta.json is never half written
    fn save(&self) -> io::Result<()> {
        let tmp = self.dir.join("meta.json.tmp");
        fs::write(&tmp, serde_json::to_vec(self)?)?;
        fs::rename(&tmp, self.dir.join("meta.json"))
    }

    pub fn data_path(&self, file: &str) -> PathBuf {
        self.dir.join("data").join(file)
    }

    pub fn get(&self, id: &str) -> Option<&Table> {
        self.tables.iter().find(|t| t.id == id)
    }

    pub fn by_name(&self, name: &str) -> Option<&Table> {
        self.tables.iter().find(|t| t.name == name)
    }

    pub fn create(&mut self, name: String, columns: Vec<(String, String)>) -> io::Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.tables.push(Table {
            id: id.clone(),
            name,
            columns,
            files: Vec::new(),
        });
        self.save()?;
        Ok(id)
    }

    pub fn delete(&mut self, id: &str) -> io::Result<bool> {
        let Some(i) = self.tables.iter().position(|t| t.id == id) else {
            return Ok(false);
        };
        let table = self.tables.remove(i);
        self.save()?;
        for f in &table.files {
            let _ = fs::remove_file(self.data_path(f));
        }
        Ok(true)
    }

    pub fn add_file(&mut self, id: &str, file: String) -> io::Result<bool> {
        let Some(t) = self.tables.iter_mut().find(|t| t.id == id) else {
            return Ok(false);
        };
        t.files.push(file);
        self.save()?;
        Ok(true)
    }
}

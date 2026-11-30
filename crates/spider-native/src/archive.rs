use crate::db::{Database, Result, id, sql_value};
use rusqlite::{params_from_iter, types::ValueRef};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, BufWriter, Read, Write},
    path::Path,
};

const VERSION: u64 = 1;
const FORMAT: &str = "spider-workspace";
const MAX_RECORD: usize = 64 * 1024 * 1024;
const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut index = 0;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = (value >> 1) ^ if value & 1 == 1 { 0xedb88320 } else { 0 };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
};

struct Checksum(u32);
impl Checksum {
    fn new() -> Self {
        Self(u32::MAX)
    }
    fn add(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 >> 8) ^ CRC_TABLE[((self.0 as u8) ^ byte) as usize];
        }
    }
    fn hex(&self) -> String {
        format!("{:08x}", !self.0)
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Table {
    name: String,
    columns: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Header<'a> {
    format: &'a str,
    version: u64,
    schema_version: usize,
    tables: &'a [Table],
}

fn quote(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}
fn io(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn record(reader: &mut impl BufRead) -> Result<Option<Vec<u8>>> {
    loop {
        // The web bound is UTF-16 units. Three UTF-8 bytes per unit is the largest valid encoding.
        let mut bytes = Vec::new();
        reader
            .take((MAX_RECORD * 3 + 2) as u64)
            .read_until(b'\n', &mut bytes)
            .map_err(io)?;
        if bytes.is_empty() {
            return Ok(None);
        }
        if bytes.last() != Some(&b'\n') {
            return Err("Backup is incomplete or a record exceeds the import memory budget".into());
        }
        if bytes.len() > MAX_RECORD
            && std::str::from_utf8(&bytes)
                .map_err(io)?
                .encode_utf16()
                .count()
                > MAX_RECORD + 1
        {
            return Err("Backup record exceeds import memory budget".into());
        }
        if bytes != b"\n" {
            return Ok(Some(bytes));
        }
    }
}

impl Database {
    fn archive_schema(&self) -> Result<Vec<Table>> {
        self.query("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name NOT IN ('schema_migrations','crawl_page_chunks') ORDER BY name", &[])?
            .into_iter().map(|row| {
                let name = row["name"].as_str().ok_or("Invalid table name")?.to_owned();
                let columns = self.query(&format!("PRAGMA table_info({})", quote(&name)), &[])?
                    .into_iter().map(|row| row["name"].as_str().unwrap().to_owned()).collect();
                Ok(Table { name, columns })
            }).collect()
    }

    fn archive_ready(&self) -> Result<()> {
        if !self.query("SELECT 1 FROM crawls WHERE state IN ('running','stopping') UNION ALL SELECT 1 FROM url_claims LIMIT 1", &[])?.is_empty() {
            return Err("Wait for active requests to finish before backing up or restoring".into());
        }
        Ok(())
    }

    pub fn backup(&self, path: &Path) -> Result<Value> {
        let temp = path.with_file_name(format!(".spidey-{}.part", id()));
        let result = self
            .transaction(|| {
                self.archive_ready()?;
                let tables = self.archive_schema()?;
                let mut out = BufWriter::new(
                    OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&temp)
                        .map_err(io)?,
                );
                let mut checksum = Checksum::new();
                let mut header = serde_json::to_vec(&Header {
                    format: FORMAT,
                    version: VERSION,
                    schema_version: crate::db::schema_version(),
                    tables: &tables,
                })
                .map_err(io)?;
                header.push(b'\n');
                checksum.add(&header);
                out.write_all(&header).map_err(io)?;
                let mut write = |value: Value| -> Result<()> {
                    let mut bytes = serde_json::to_vec(&value).map_err(io)?;
                    bytes.push(b'\n');
                    checksum.add(&bytes);
                    out.write_all(&bytes).map_err(io)
                };
                let mut count = 0_u64;
                for table in &tables {
                    let columns = table
                        .columns
                        .iter()
                        .map(|name| quote(name))
                        .collect::<Vec<_>>()
                        .join(",");
                    let mut stmt = self
                        .conn
                        .prepare(&format!(
                            "SELECT {columns} FROM {} ORDER BY rowid",
                            quote(&table.name)
                        ))
                        .map_err(io)?;
                    let mut rows = stmt.query([]).map_err(io)?;
                    while let Some(row) = rows.next().map_err(io)? {
                        let values = (0..table.columns.len())
                            .map(|column| {
                                Ok(match row.get_ref(column).map_err(io)? {
                                    ValueRef::Null => Value::Null,
                                    ValueRef::Integer(v) => json!(v),
                                    ValueRef::Real(v) if v.is_finite() => json!(v),
                                    ValueRef::Text(v) => json!(std::str::from_utf8(v).map_err(io)?),
                                    _ => {
                                        return Err(
                                            "Workspace contains an unsupported backup value".into(),
                                        );
                                    }
                                })
                            })
                            .collect::<Result<Vec<_>>>()?;
                        write(json!({"table":table.name,"values":values}))?;
                        count += 1;
                    }
                }
                writeln!(
                    out,
                    "{}",
                    json!({"end":true,"rows":count,"crc32":checksum.hex()})
                )
                .map_err(io)?;
                out.flush().map_err(io)?;
                out.get_ref().sync_all().map_err(io)?;
                Ok(count)
            })
            .and_then(|count| {
                fs::rename(&temp, path).map_err(io)?;
                Ok(json!({"rows":count}))
            });
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }

    pub fn restore(&self, path: &Path) -> Result<Value> {
        let mut reader = BufReader::new(File::open(path).map_err(io)?);
        let header_bytes = record(&mut reader)?.ok_or("Backup is incomplete")?;
        let header: Value = serde_json::from_slice(&header_bytes).map_err(io)?;
        let tables = self.archive_schema()?;
        if header["format"] != FORMAT
            || header["version"] != VERSION
            || !header["schemaVersion"]
                .as_u64()
                .is_some_and(|v| (12..=crate::db::schema_version() as u64).contains(&v))
            || serde_json::from_value::<Vec<Table>>(header["tables"].clone())
                .ok()
                .as_ref()
                != Some(&tables)
        {
            return Err("Backup format or schema version is incompatible".into());
        }
        self.transaction(|| {
            self.archive_ready()?;
            self.batch("PRAGMA defer_foreign_keys=ON; DELETE FROM crawl_page_chunks")?;
            for table in tables.iter().rev() { self.batch(&format!("DELETE FROM {}", quote(&table.name)))?; }
            let mut inserts = tables.iter().map(|table| {
                let columns = table.columns.iter().map(|name| quote(name)).collect::<Vec<_>>().join(",");
                let bindings = vec!["?"; table.columns.len()].join(",");
                let sql = format!("INSERT INTO {}({columns}) VALUES({bindings})", quote(&table.name));
                Ok((table.name.as_str(), (table.columns.len(), self.conn.prepare(&sql).map_err(io)?)))
            }).collect::<Result<std::collections::HashMap<_, _>>>()?;
            let mut checksum = Checksum::new();
            checksum.add(&header_bytes);
            let mut count = 0_u64;
            loop {
                let bytes = record(&mut reader)?.ok_or("Backup is incomplete")?;
                let row: Value = serde_json::from_slice(&bytes).map_err(io)?;
                if row["end"] == true {
                    if row["rows"] != count || row["crc32"] != checksum.hex() {
                        return Err("Backup row count or checksum does not match".into());
                    }
                    if record(&mut reader)?.is_some() { return Err("Backup has data after its completion marker".into()); }
                    break;
                }
                let (columns, insert) = inserts.get_mut(row["table"].as_str().unwrap_or("")).ok_or("Invalid backup record")?;
                let values = row["values"].as_array().filter(|values| values.len() == *columns &&
                    values.iter().all(|v| v.is_null() || v.is_string() || v.is_number())).ok_or("Invalid backup record")?;
                insert.execute(params_from_iter(values.iter().map(sql_value))).map_err(io)?;
                checksum.add(&bytes);
                count += 1;
            }
            self.archive_ready()?;
            for sql in [
                "SELECT 1 FROM page_metadata WHERE indexability NOT IN ('indexable','non_indexable','unknown') LIMIT 1",
                "SELECT 1 FROM fetches WHERE body_state NOT IN ('complete','skipped','truncated') OR size_state NOT IN ('measured','declared','partial','unknown') LIMIT 1",
                "SELECT 1 FROM crawl_settings WHERE NOT json_valid(settings_json) LIMIT 1",
                "SELECT 1 FROM crawl_events WHERE NOT json_valid(payload_json) LIMIT 1",
                "SELECT 1 FROM issue_occurrences WHERE NOT json_valid(evidence_json) LIMIT 1",
                "SELECT 1 FROM projects WHERE id<>'default' LIMIT 1",
                "PRAGMA foreign_key_check",
            ] {
                if !self.query(sql, &[])?.is_empty() { return Err("Backup database integrity check failed".into()); }
            }
            if self.query("PRAGMA quick_check(1)", &[])?[0]["quick_check"] != "ok"
                || self.query("SELECT id FROM projects WHERE id='default'", &[])?.len() != 1 {
                return Err("Backup database integrity check failed".into());
            }
            Ok(json!({"rows":count}))
        })
    }
}

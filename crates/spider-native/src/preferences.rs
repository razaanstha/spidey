use crate::db::{Result, id, required};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

const LIMIT: u64 = 1024 * 1024;

pub fn saved_views(database: &Path, command: &str, payload: &Value) -> Result<Value> {
    let path = database.with_extension("views.json");
    let mut views: Vec<Value> = match File::open(&path) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() as u64 > LIMIT {
                return Err("Saved views exceed the storage limit".into());
            }
            serde_json::from_slice(&bytes)
                .map_err(|e| format!("Could not read saved views: {e}"))?
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.to_string()),
    };
    match command {
        "views.saved_list" => return Ok(json!({"views":views})),
        "views.saved_create" => {
            let name = required(payload, "name")?.trim();
            let view = payload["view"].as_object().ok_or("Choose a table view")?;
            if name.is_empty() || name.encode_utf16().count() > 60 {
                return Err("Use a name between 1 and 60 characters".into());
            }
            if views.len() >= 20 {
                return Err("20 views saved. Remove a view to make room.".into());
            }
            views.push(json!({"id":id(),"name":name,"view":view}));
        }
        "views.saved_delete" => {
            let view_id = required(payload, "id")?;
            let index = views
                .iter()
                .position(|view| view["id"] == view_id)
                .ok_or("Saved view no longer exists")?;
            views.remove(index);
        }
        _ => return Err("Unknown saved view command".into()),
    }
    let data = serde_json::to_vec(&views).map_err(|e| e.to_string())?;
    if data.len() as u64 > LIMIT {
        return Err("Saved views exceed the storage limit".into());
    }
    let temp = path.with_file_name(format!(".spidey-{}.part", id()));
    let result = (|| -> std::io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(&data)?;
        file.sync_all()?;
        fs::rename(&temp, &path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result.map_err(|error| error.to_string())?;
    Ok(json!({"views":views}))
}

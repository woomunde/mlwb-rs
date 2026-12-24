// SQLite 持久层：线程 / 消息 / 事件溯源（对标 T3 Code 的 thread/turn/event-sourcing）。
// keys 表存 Provider 密钥（M1 简化明文 + 权限收紧，M2 迁 DPAPI）。
use rusqlite::Connection;
use std::sync::Mutex;

pub struct Db {
    pub conn: Mutex<Connection>,
}

pub fn init_db(app_dir: &std::path::Path) -> Result<Db, String> {
    std::fs::create_dir_all(app_dir).map_err(|e| e.to_string())?;
    let db_path = app_dir.join("mlwb.db");
    let conn = Connection::open(&db_path).map_err(|e| e.to_string())?;
    conn.execute_batch(
        r#"
        PRAGMA journal_mode = WAL;
        CREATE TABLE IF NOT EXISTS threads (
          id TEXT PRIMARY KEY,
          title TEXT NOT NULL,
          created_at TEXT NOT NULL,
          updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS messages (
          id TEXT PRIMARY KEY,
          thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
          role TEXT NOT NULL,            -- user | assistant | system | tool
          content TEXT NOT NULL,
          provider TEXT,                 -- 产生该消息的 provider/agent id
          model TEXT,
          created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(thread_id, created_at);
        CREATE TABLE IF NOT EXISTS keys (
          provider TEXT PRIMARY KEY,
          key TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS events (
          id INTEGER PRIMARY KEY AUTOINCREMENT,
          thread_id TEXT,
          type TEXT NOT NULL,
          payload TEXT NOT NULL,
          created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS settings (
          key TEXT PRIMARY KEY,
          value TEXT NOT NULL
        );
        "#,
    )
    .map_err(|e| e.to_string())?;
    Ok(Db { conn: Mutex::new(conn) })
}

#[derive(Clone, serde::Serialize)]
pub struct Thread {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, serde::Serialize)]
pub struct Message {
    pub id: String,
    pub thread_id: String,
    pub role: String,
    pub content: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub created_at: String,
}

impl Db {
    pub fn thread_create(&self, title: &str) -> Result<Thread, String> {
        let now = chrono::Utc::now().to_rfc3339();
        let id = uuid::Uuid::new_v4().to_string();
        {
            let conn = self.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO threads (id, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
                rusqlite::params![id, title, now],
            )
            .map_err(|e| e.to_string())?;
        }
        self.event(&id, "thread.created", title)?;
        Ok(Thread { id, title: title.to_string(), created_at: now.clone(), updated_at: now })
    }

    pub fn thread_list(&self) -> Result<Vec<Thread>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT id, title, created_at, updated_at FROM threads ORDER BY updated_at DESC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Thread {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    created_at: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn thread_rename(&self, id: &str, title: &str) -> Result<(), String> {
        let now = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE threads SET title = ?2, updated_at = ?3 WHERE id = ?1",
            rusqlite::params![id, title, &now],
        )
        .map_err(|e| e.to_string())?;
        drop(conn);
        self.event(id, "thread.renamed", title)
    }

    pub fn thread_delete(&self, id: &str) -> Result<(), String> {
        {
            let conn = self.conn.lock().unwrap();
            conn.execute("DELETE FROM messages WHERE thread_id = ?1", [id]).map_err(|e| e.to_string())?;
            conn.execute("DELETE FROM threads WHERE id = ?1", [id]).map_err(|e| e.to_string())?;
        }
        self.event(id, "thread.deleted", "")
    }

    pub fn message_append(&self, thread_id: &str, role: &str, content: &str, provider: Option<&str>, model: Option<&str>) -> Result<Message, String> {
        let now = chrono::Utc::now().to_rfc3339();
        let id = uuid::Uuid::new_v4().to_string();
        {
            let conn = self.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO messages (id, thread_id, role, content, provider, model, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                rusqlite::params![id, thread_id, role, content, provider, model, now],
            )
            .map_err(|e| e.to_string())?;
            conn.execute("UPDATE threads SET updated_at = ?2 WHERE id = ?1", [thread_id, &now]).map_err(|e| e.to_string())?;
        }
        Ok(Message {
            id, thread_id: thread_id.into(), role: role.into(),
            content: content.into(), provider: provider.map(Into::into),
            model: model.map(Into::into), created_at: now,
        })
    }

    pub fn message_list(&self, thread_id: &str) -> Result<Vec<Message>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT id, thread_id, role, content, provider, model, created_at FROM messages WHERE thread_id = ?1 ORDER BY created_at ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([thread_id], |r| {
                Ok(Message {
                    id: r.get(0)?,
                    thread_id: r.get(1)?,
                    role: r.get(2)?,
                    content: r.get(3)?,
                    provider: r.get(4)?,
                    model: r.get(5)?,
                    created_at: r.get(6)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    // 拼装 LLM 上下文（user/assistant 交替，system 不回传）
    pub fn history_for_chat(&self, thread_id: &str) -> Result<Vec<(String, String)>, String> {
        let msgs = self.message_list(thread_id)?;
        Ok(msgs.into_iter().filter(|m| m.role == "user" || m.role == "assistant").map(|m| (m.role, m.content)).collect())
    }

    pub fn event(&self, thread_id: &str, etype: &str, payload: &str) -> Result<(), String> {
        let now = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO events (thread_id, type, payload, created_at) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![thread_id, etype, payload, now],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn key_set(&self, provider: &str, key: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO keys (provider, key) VALUES (?1, ?2) ON CONFLICT(provider) DO UPDATE SET key = ?2",
            [provider, key],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn key_get(&self, provider: &str) -> Result<Option<String>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT key FROM keys WHERE provider = ?1").map_err(|e| e.to_string())?;
        let mut rows = stmt.query([provider]).map_err(|e| e.to_string())?;
        match rows.next().map_err(|e| e.to_string())? {
            Some(r) => Ok(Some(r.get(0).map_err(|e| e.to_string())?)),
            None => Ok(None),
        }
    }

    // ---------- 设置（审批档位等 KV） ----------
    pub fn setting_get(&self, key: &str) -> Result<Option<String>, String> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT value FROM settings WHERE `key` = ?1").map_err(|e| e.to_string())?;
        let mut rows = stmt.query([key]).map_err(|e| e.to_string())?;
        match rows.next().map_err(|e| e.to_string())? {
            Some(r) => Ok(Some(r.get(0).map_err(|e| e.to_string())?)),
            None => Ok(None),
        }
    }

    pub fn setting_set(&self, key: &str, value: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO settings (`key`, value) VALUES (?1, ?2) ON CONFLICT(`key`) DO UPDATE SET value = ?2",
            [key, value],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }
}

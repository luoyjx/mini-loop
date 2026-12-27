//! Extension state is an additive, namespaced table, separate from v7 transcripts.
//! A writer serializes read/modify/write with SQLite's immediate transaction.
//! Reads of databases from earlier runtimes must not create or migrate anything.
use crate::sqlite::Connection;
use crate::{Store, StoreError};
use ml_protocol::{Json, Masked, Object, SessionId, json::Style};

fn read(db: &Connection, session: &SessionId, name: &str) -> Result<Object, StoreError> {
    let mut exists =
        db.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='ml_features'")?;
    exists.bind(&[])?;
    if exists.step()?.is_none() {
        return Ok(Object::default());
    }
    let mut rows = db.prepare("SELECT data FROM ml_features WHERE session_id=?1 AND name=?2")?;
    rows.bind(&[session.as_str().into(), name.into()])?;
    let Some(row) = rows.step()? else {
        return Ok(Object::default());
    };
    let raw = row.text(0)?;
    match Json::parse(&raw) {
        Ok(Json::Object(value)) => Ok(value),
        _ => Err(StoreError::Unusable("invalid extension state".into())),
    }
}

impl Store {
    /// Read a single extension namespace without changing the database.
    pub fn feature(&self, session: &SessionId, name: &str) -> Result<Object, StoreError> {
        read(&self.connection(), session, name)
    }
    /// The callback must be synchronous, must not re-enter the store and may refuse
    /// the write. Deleting the parent from any runtime also removes its extensions.
    pub fn update_feature<T>(
        &self,
        session: &SessionId,
        holder: &str,
        name: &str,
        update: impl FnOnce(Object) -> Result<(T, Masked<Object>), String>,
    ) -> Result<T, StoreError> {
        let db = self.connection();
        let tx = db.begin()?;
        db.execute("CREATE TABLE IF NOT EXISTS ml_features(session_id TEXT NOT NULL,name TEXT NOT NULL,data TEXT NOT NULL,PRIMARY KEY(session_id,name))", &[])?;
        db.execute("CREATE TRIGGER IF NOT EXISTS ml_features_cleanup AFTER DELETE ON sessions BEGIN DELETE FROM ml_features WHERE session_id=OLD.session_id; END", &[])?;
        let (result, next) = update(read(&db, session, name)?).map_err(StoreError::Unusable)?;
        let data = next.write(Style::UNICODE);
        if db.execute("INSERT INTO ml_features(session_id,name,data) SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM sessions WHERE session_id=?1 AND lease_owner=?4 AND lease_until>=?5) ON CONFLICT(session_id,name) DO UPDATE SET data=excluded.data",
            &[session.as_str().into(),name.into(),(&data).into(),holder.into(),ml_protocol::clock::now().into()])? != 1 {
            return Err(StoreError::Unusable("session no longer exists or lease lost".into()))
        }
        tx.commit()?;
        Ok(result)
    }
}

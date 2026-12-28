use super::{Store, atomic};
use crate::{Error, Result, application::wallpaper::Session};

impl Store {
    pub(crate) fn read_session(&self) -> Result<Session> {
        let session: Session =
            atomic::read_json(&self.state.join("session.json"))?.unwrap_or_default();
        if session.schema_version != 1 {
            return Err(Error::new(
                "This wallpaper state was created by an unsupported Daylight version",
            ));
        }
        session.check()?;
        Ok(session)
    }

    pub(crate) fn write_session(&self, session: &Session) -> Result<()> {
        atomic::write_json(&self.state.join("session.json"), session)
    }
}

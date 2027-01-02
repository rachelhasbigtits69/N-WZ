//! Parsing login session strings (Pyrogram, Telethon, VaeGram). `Session::parse`: reads one; `SessionError`: names the
//! setting, never the value. The string holds the auth key, so never log it.

use rmlx_types::Secret;
use thiserror::Error;
use vaegram::storage::session_string;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub dc: i32,
    pub api_id: i32,
    pub user_id: i64,
    pub bot: bool,
    pub test: bool,
    pub string: Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{setting} isn't a session string RMLX can read: {reason}")]
pub struct SessionError {
    pub setting: String,
    pub reason: &'static str,
}

impl Session {
    pub fn parse(setting: impl Into<String>, value: &str) -> Result<Self, SessionError> {
        let data = session_string::parse(value).map_err(|reason| SessionError { setting: setting.into(), reason })?;
        Ok(Self {
            dc: data.dc_id,
            api_id: data.api_id,
            user_id: data.user_id,
            bot: data.is_bot,
            test: data.test_mode,
            string: Secret::new(value),
        })
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use vaegram::storage::{SessionData, session_string};

    use super::Session;

    const PYROGRAM_V2: &str = "BAAAB_gABFvg5VK04Nvtmf1L65s03AxSObkjt6Eesd3JCYDC3Te7IOgDpq6LjrdfIonPkO_bUyHE036PQiHh8SPzukagH_VUsETNAXmbof9kzCCpf5fRyVyCiQK2_nBCX1Vz296LK8nDEFiL5Cn6RI7761AaWybWHHZ1ku29NP3LoMq3YRcnzPEx8vtA8qlpmJGBuNaO9AEFe7kAT4eOWgBSPBTLQvNZ01lO1mR355IAlQquEQBdXvsBCBgLrX08Qu8qxNNoznWkMdhZEVYD37xwjkpSAcRE-LixwxJDMsqOxiE0RmxYq1Oz9aPKqdV4K-USFY-r6aqKpOw3Sw3KuIkOI1Tf0AAAAAE_84njAA";
    const PYROGRAM_OLD: &str = "AgDYKd6O9pdgZsACrU9Ob6yfRB88QFdqa30s9UKW7QICPJh_fAMjC64muXnqKARPigJtwizsBOBEMntwtp75rahVygBCZ6QBSviqEMBd_cRUIXzZQj6JwVp2TMQE9fOrMz7lMqqPez-0dfh2D0klm6JUbdb4k2zAKM9oybpN-LR32mCa8sNlQBpGzzqHJtSE43JG6U6HwZm6BnOTmvOjmmDyfrq3X2mhZAjsZnVbJpdgTdkslwm4Bdce_6qTx2zbTAquHnv8gw6R_0SqW0bgPbuc90o_b0kFSlFG47iHYLqQ4e6_tkEfEKh7DEG3DgXTiC8Wsc44lDcHYjPG-_4ua1fwAAvbKAE";

    fn fields(s: &Session) -> (i32, i32, i64, bool, bool) {
        (s.dc, s.api_id, s.user_id, s.bot, s.test)
    }

    #[test]
    fn pyrogram_v2_decodes() {
        assert_eq!(PYROGRAM_V2.len(), 362);
        let session = Session::parse("USER_SESSION_STRING", PYROGRAM_V2).unwrap();
        assert_eq!(fields(&session), (4, 2040, 5_367_892_451, false, false));
        assert_eq!(session.string.expose(), PYROGRAM_V2);
    }

    #[test]
    fn older_pyrogram_and_vaegram_strings_decode() {
        assert_eq!(PYROGRAM_OLD.len(), 351);
        let old = Session::parse("HELPER_STRINGS", PYROGRAM_OLD).unwrap();
        assert_eq!(fields(&old), (2, 0, 777_000, true, false));
        let mut data = SessionData::new(5, [7; 256]);
        (data.api_id, data.user_id) = (99, 12);
        let vaegram = Session::parse("HELPER_STRINGS", &session_string::export(&data)).unwrap();
        assert_eq!(fields(&vaegram), (5, 99, 12, false, false));
    }

    #[test]
    fn errors_and_debug_never_show_the_value() {
        let session = Session::parse("USER_SESSION_STRING", PYROGRAM_V2).unwrap();
        assert!(!format!("{session:?}").contains(&PYROGRAM_V2[..40]));
        let damaged = &PYROGRAM_V2[..300];
        let error = Session::parse("USER_SESSION_STRING", damaged).unwrap_err();
        assert_eq!(error.setting, "USER_SESSION_STRING");
        let shown = format!("{error} {error:?}");
        assert!(shown.starts_with("USER_SESSION_STRING ") && !shown.contains(&damaged[..20]), "{shown}");
    }

    proptest! {
        #[test]
        fn garbage_is_a_typed_error(value in "\\PC{0,350}") {
            let parsed = Session::parse("USER_SESSION_STRING", &value);
            prop_assert!(parsed.is_err());
        }

        #[test]
        fn base64_of_any_length_never_panics(value in "[A-Za-z0-9_-]{0,500}") {
            let _ = Session::parse("USER_SESSION_STRING", &value);
        }
    }
}

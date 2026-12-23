//! The telemetry gates as the shell drives them
//! ([`fleetify_host::telemetry`]).

pub use fleetify_host::telemetry::*;

#[cfg(test)]
mod telemetry_config_tests {
    use super::*;
    use crate::shell::config;
    use fleetify_backend::services::telemetry::{cloud_enabled, posthog, set_cloud_enabled};

    use tauri::async_runtime::block_on;

    /// The gates are process-wide, so the tests that flip them take turns.
    static GATES: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Puts both gates back as they were, also when the test fails.
    struct RestoreGates {
        posthog: bool,
        cloud: bool,
    }

    impl RestoreGates {
        fn now() -> Self {
            Self {
                posthog: posthog::is_enabled(),
                cloud: cloud_enabled(),
            }
        }
    }

    impl Drop for RestoreGates {
        fn drop(&mut self) {
            posthog::set_enabled(self.posthog);
            block_on(set_cloud_enabled(self.cloud));
        }
    }

    #[test]
    fn telemetry_config_reports_the_live_gates() {
        let _turn = GATES.lock().unwrap_or_else(|e| e.into_inner());
        let _restore = RestoreGates::now();
        let dir = tempfile::tempdir().unwrap();

        // After a failed save the gates differ from the saved choices, and a
        // re-mounted Settings card has to show the gates.
        posthog::set_enabled(true);
        block_on(set_cloud_enabled(false));
        assert_eq!(
            telemetry_config_now("device-1".into(), Some(dir.path())),
            serde_json::json!({
                "distinct_id": "device-1",
                "posthog_enabled": true,
                "cloud_enabled": false,
                "cloud_choice": null,
            })
        );

        posthog::set_enabled(false);
        block_on(set_cloud_enabled(true));
        assert_eq!(
            telemetry_config_now("device-1".into(), Some(dir.path())),
            serde_json::json!({
                "distinct_id": "device-1",
                "posthog_enabled": false,
                "cloud_enabled": true,
                "cloud_choice": null,
            })
        );
    }

    #[test]
    fn telemetry_config_reports_the_saved_cloud_choice() {
        let dir = tempfile::tempdir().unwrap();
        let reported = |dir: Option<&std::path::Path>| {
            telemetry_config_now("device-1".into(), dir)["cloud_choice"].clone()
        };

        // Nothing saved yet, or an install that finished onboarding before
        // it asked: no choice, so the renderer asks.
        assert_eq!(reported(Some(dir.path())), serde_json::Value::Null);
        config::save_config_to(dir.path(), &serde_json::json!({"onboardingComplete": true}))
            .unwrap();
        assert_eq!(reported(Some(dir.path())), serde_json::Value::Null);

        config::persist_cloud_choice(dir.path(), true).unwrap();
        assert_eq!(reported(Some(dir.path())), serde_json::json!(true));
        config::persist_cloud_choice(dir.path(), false).unwrap();
        assert_eq!(reported(Some(dir.path())), serde_json::json!(false));

        // An opt-out from the old switch is a choice too.
        let legacy = tempfile::tempdir().unwrap();
        config::save_config_to(
            legacy.path(),
            &serde_json::json!({"telemetryEnabled": false}),
        )
        .unwrap();
        assert_eq!(reported(Some(legacy.path())), serde_json::json!(false));

        // A settings file that can't be read, or a settings folder that
        // can't be found, keeps sync off, as startup does.
        let unreadable = tempfile::tempdir().unwrap();
        std::fs::create_dir(unreadable.path().join("fleet.config.json")).unwrap();
        assert_eq!(reported(Some(unreadable.path())), serde_json::json!(false));
        assert_eq!(reported(None), serde_json::json!(false));
    }
    #[test]
    fn startup_restore_closes_sync_when_the_saved_choice_is_off() {
        let _turn = GATES.lock().unwrap_or_else(|e| e.into_inner());
        let _restore = RestoreGates::now();
        let set_since_launch = tokio::sync::Mutex::new(false);
        block_on(set_cloud_enabled(true));
        block_on(finish_cloud_sync_restore_with(&set_since_launch, false));
        assert!(!cloud_enabled());
    }

    #[test]
    fn startup_restore_never_opens_sync() {
        // The early restore opens the gate when the saved choice is on; the
        // late one only ever closes it.
        let _turn = GATES.lock().unwrap_or_else(|e| e.into_inner());
        let _restore = RestoreGates::now();
        let set_since_launch = tokio::sync::Mutex::new(false);
        block_on(set_cloud_enabled(false));
        block_on(finish_cloud_sync_restore_with(&set_since_launch, true));
        assert!(!cloud_enabled());
    }

    #[test]
    fn startup_restore_keeps_a_choice_made_in_settings_since_launch() {
        // The save failed, so the saved choice still says the opposite of
        // what the user picked this session. The restore must not undo it.
        let _turn = GATES.lock().unwrap_or_else(|e| e.into_inner());
        let _restore = RestoreGates::now();
        let set_since_launch = tokio::sync::Mutex::new(false);
        block_on(set_cloud_sync(&set_since_launch, true));
        block_on(finish_cloud_sync_restore_with(&set_since_launch, false));
        assert!(cloud_enabled(), "a turned-on gate stays on");

        block_on(set_cloud_sync(&set_since_launch, false));
        block_on(finish_cloud_sync_restore_with(&set_since_launch, true));
        assert!(!cloud_enabled(), "a turned-off gate stays off");
    }
}

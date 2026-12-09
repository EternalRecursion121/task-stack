use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use proptest::prelude::*;
use tempfile::tempdir;

use task_stack_core::{CaptureScope, JumpOptions, Provider, ProviderError, ProviderHealth, Target};
use task_stack_providers::{
    collapse_scene_by_monitor, validate_http_url, validate_window_id, validate_workspace_name,
    AerospaceProvider, CmdOutput, CommandRunner, UrlOpener, UrlProvider, MAX_SCENE_WORKSPACES,
};

// Serialize tests that temporarily mutate process-global PATH.
static PATH_LOCK: Mutex<()> = Mutex::new(());

#[derive(Default)]
struct CountingRunner {
    calls: Mutex<usize>,
}

struct SharedCounter(Arc<CountingRunner>);

impl CommandRunner for SharedCounter {
    fn run(&self, _args: &[&str]) -> Result<CmdOutput, std::io::Error> {
        *self.0.calls.lock().unwrap() += 1;
        Ok(CmdOutput {
            success: true,
            stdout: String::new(),
            stderr: String::new(),
        })
    }
}

#[derive(Default)]
struct CountingOpener {
    calls: Mutex<usize>,
}

struct SharedOpener(Arc<CountingOpener>);

impl UrlOpener for SharedOpener {
    fn open(&self, _url: &str) -> Result<(), std::io::Error> {
        *self.0.calls.lock().unwrap() += 1;
        Ok(())
    }
}

#[test]
fn hostile_aerospace_targets_are_rejected_before_running_any_subprocess() {
    let counter = Arc::new(CountingRunner::default());
    let provider = AerospaceProvider::with_runner(SharedCounter(Arc::clone(&counter)));

    let bad_targets = vec![
        Target::AerospaceWorkspace {
            workspace: "--help".into(),
        },
        Target::AerospaceWorkspace {
            workspace: "-e".into(),
        },
        Target::AerospaceWorkspace {
            workspace: "".into(),
        },
        Target::AerospaceWorkspace {
            workspace: "   ".into(),
        },
        Target::AerospaceWorkspace {
            workspace: "dev\n--all".into(),
        },
        Target::AerospaceWorkspace {
            workspace: "dev\0null".into(),
        },
        Target::AerospaceWorkspace {
            workspace: "x".repeat(300),
        },
        Target::AerospaceWindow {
            window_id: "--all".into(),
        },
        Target::AerospaceWindow {
            window_id: "12; rm -rf /".into(),
        },
        Target::AerospaceWindow {
            window_id: "".into(),
        },
        Target::AerospaceScene { workspaces: vec![] },
        Target::AerospaceScene {
            workspaces: (0..10_000).map(|i| format!("ws{i}")).collect(),
        },
        Target::AerospaceScene {
            workspaces: (0..=MAX_SCENE_WORKSPACES)
                .map(|i| format!("ws{i}"))
                .collect(),
        },
        Target::AerospaceScene {
            workspaces: vec!["1".into(), "--inject".into(), "2".into()],
        },
    ];

    for target in bad_targets {
        let res = provider.jump(&target, &JumpOptions::default());
        assert!(
            matches!(res, Err(ProviderError::InvalidTarget(_))),
            "expected InvalidTarget for {target:?}, got {res:?}"
        );
    }

    assert_eq!(
        *counter.calls.lock().unwrap(),
        0,
        "no subprocess should have been invoked for hostile targets"
    );
}

#[test]
fn hostile_urls_including_newlines_and_control_chars_are_rejected() {
    let counter = Arc::new(CountingOpener::default());
    let provider = UrlProvider::with_opener(SharedOpener(Arc::clone(&counter)));

    let bad_urls = [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "-a Terminal",
        "/Applications/Terminal.app",
        "http://example.com\n/evil",
        "https://example.com\r\nX-Injected: 1",
        "https://example.com\t/tab",
        "https://example.com\0/nul",
        "http:///no-host",
        "https://",
        "ftp://example.com/file",
        &format!("https://example.com/{}", "a".repeat(9000)),
    ];

    for bad in bad_urls {
        let res = provider.jump(
            &Target::Url {
                url: bad.to_string(),
            },
            &JumpOptions::default(),
        );
        assert!(
            matches!(res, Err(ProviderError::InvalidTarget(_))),
            "expected InvalidTarget for '{bad}', got {res:?}"
        );
    }

    assert_eq!(*counter.calls.lock().unwrap(), 0);
}

#[test]
fn fake_aerospace_script_on_path_end_to_end_ok_disabled_garbage_hang_and_missing() {
    let _guard = PATH_LOCK.lock().unwrap();
    let orig_path = std::env::var_os("PATH").unwrap_or_default();

    let dir = tempdir().unwrap();
    let script_path = dir.path().join("aerospace");
    let log_path = dir.path().join("calls.log");

    // Fake aerospace shell script controlled by FAKE_AERO_MODE env var.
    let script = format!(
        r#"#!/bin/sh
echo "$@" >> "{log}"
case "$FAKE_AERO_MODE" in
  ok)
    if [ "$1" = "list-workspaces" ] && [ "$2" = "--focused" ]; then
      echo "2"
    elif [ "$1" = "list-workspaces" ] && [ "$2" = "--monitor" ]; then
      printf "1\n2\n3\n"
    elif [ "$1" = "list-workspaces" ] && [ "$2" = "--all" ]; then
      printf "1|m1\n2|m1\n3|m2\n"
    fi
    exit 0
    ;;
  disabled)
    echo "AeroSpace server is disabled" >&2
    exit 1
    ;;
  garbage)
    printf "\000\001not-a-pipe-line\n--flag-ws\n   \nvalid_ws\n"
    exit 0
    ;;
  hang)
    sleep 10
    exit 0
    ;;
  inherited-pipes)
    sleep 2 &
    echo "2"
    exit 0
    ;;
  *)
    echo "unexpected mode" >&2
    exit 1
    ;;
esac
"#,
        log = log_path.display()
    );
    fs::write(&script_path, script).unwrap();
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();

    let new_path = format!("{}:{}", dir.path().display(), orig_path.to_string_lossy());
    std::env::set_var("PATH", &new_path);

    let provider = AerospaceProvider::system_with_path_lookup(Duration::from_millis(250));

    // 1. OK mode: status, scene capture, and collapsed scene jump.
    std::env::set_var("FAKE_AERO_MODE", "ok");
    let st = provider.status();
    assert_eq!(st.health, ProviderHealth::Ready);

    let cap = provider.capture(CaptureScope::Scene).unwrap();
    assert_eq!(
        cap.target,
        Target::AerospaceScene {
            workspaces: vec!["1".into(), "3".into(), "2".into()]
        }
    );

    provider.jump(&cap.target, &JumpOptions::default()).unwrap();
    let logged = fs::read_to_string(&log_path).unwrap();
    assert!(logged.contains("workspace 3"));
    assert!(logged.contains("workspace 2"));
    // Workspace 1 shares monitor m1 with focused workspace 2 -> collapsed away!
    assert!(!logged.contains("workspace 1"));

    // 2. Disabled server mode.
    std::env::set_var("FAKE_AERO_MODE", "disabled");
    let st = provider.status();
    assert_eq!(st.health, ProviderHealth::NeedsSetup);
    assert_eq!(st.setup_label.as_deref(), Some("Enable server"));

    // 3. Garbage output mode: invalid/control/--flag lines are filtered safely.
    std::env::set_var("FAKE_AERO_MODE", "garbage");
    let scene = provider.visible_scene().unwrap();
    assert_eq!(scene, vec!["valid_ws".to_string()]);

    // 4. Hang mode: killed promptly by timeout instead of blocking for 10s.
    std::env::set_var("FAKE_AERO_MODE", "hang");
    let start = Instant::now();
    let err = provider.focused_workspace().unwrap_err();
    let elapsed = start.elapsed();
    assert!(
        err.to_string().contains("timed out"),
        "expected timeout error, got: {err}"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "timeout took too long: {elapsed:?}"
    );

    // The parent can exit while a helper still owns its output pipes.
    std::env::set_var("FAKE_AERO_MODE", "inherited-pipes");
    let start = Instant::now();
    let _ = provider.focused_workspace();
    let inherited_pipe_elapsed = start.elapsed();

    // 5. Missing binary mode: empty PATH dir without aerospace.
    let empty_dir = tempdir().unwrap();
    std::env::set_var("PATH", empty_dir.path());
    let st = provider.status();
    assert_eq!(st.health, ProviderHealth::Unavailable);
    assert_eq!(st.summary, "not installed");

    // Restore PATH and clean up env var.
    std::env::set_var("PATH", &orig_path);
    std::env::remove_var("FAKE_AERO_MODE");
    assert!(
        inherited_pipe_elapsed < Duration::from_secs(1),
        "subprocess deadline did not cover pipe readers: {inherited_pipe_elapsed:?}"
    );
}

proptest! {
    #[test]
    fn prop_collapse_scene_never_grows_and_preserves_last_workspace(
        names in prop::collection::vec("[a-z0-9]{1,4}", 1..10),
        monitors in prop::collection::vec(0u8..4, 1..10),
    ) {
        let mut map = HashMap::new();
        for (i, name) in names.iter().enumerate() {
            map.insert(name.clone(), format!("m{}", monitors[i % monitors.len()]));
        }
        let collapsed = collapse_scene_by_monitor(&names, Some(&map));
        prop_assert!(collapsed.len() <= names.len());
        prop_assert_eq!(collapsed.last(), names.last());
    }

    #[test]
    fn prop_validate_workspace_rejects_leading_dash(suffix in ".*") {
        let bad = format!("-{suffix}");
        prop_assert!(validate_workspace_name(&bad).is_err());
    }

    #[test]
    fn prop_validate_window_id_accepts_only_positive_u64(s in ".*") {
        let is_valid = !s.is_empty()
            && s.chars().all(|c| c.is_ascii_digit())
            && s.parse::<u64>().ok().is_some_and(|n| n > 0);
        prop_assert_eq!(validate_window_id(&s).is_ok(), is_valid);
    }

    #[test]
    fn prop_validate_http_url_rejects_control_chars(
        prefix in "https://example\\.com/[a-z]{0,8}",
        ctrl in prop::sample::select(vec!['\0', '\n', '\r', '\t', '\x1b']),
        suffix in "[a-z]{0,8}",
    ) {
        let bad = format!("{prefix}{ctrl}{suffix}");
        prop_assert!(validate_http_url(&bad).is_err());
    }
}

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use task_stack_core::{
    CaptureScope, JumpMode, JumpOptions, Provider, ProviderError, ProviderHealth, ProviderRegistry,
    Target,
};
use task_stack_providers::{
    collapse_scene_by_monitor, validate_http_url, AerospaceProvider, CmdOutput, CommandRunner,
    UrlOpener, UrlProvider,
};

struct MockRunner {
    responses: Mutex<VecDeque<Result<CmdOutput, std::io::Error>>>,
    calls: Mutex<Vec<Vec<String>>>,
}

impl MockRunner {
    fn new(responses: Vec<Result<CmdOutput, std::io::Error>>) -> Arc<Self> {
        Arc::new(Self {
            responses: Mutex::new(responses.into()),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }
}

struct SharedRunner(Arc<MockRunner>);

impl CommandRunner for SharedRunner {
    fn run(&self, args: &[&str]) -> Result<CmdOutput, std::io::Error> {
        self.0
            .calls
            .lock()
            .unwrap()
            .push(args.iter().map(|s| s.to_string()).collect());
        self.0
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected aerospace call in test")
    }
}

fn ok_out(stdout: &str) -> Result<CmdOutput, std::io::Error> {
    Ok(CmdOutput {
        success: true,
        stdout: stdout.to_string(),
        stderr: String::new(),
    })
}

fn err_out(stderr: &str) -> Result<CmdOutput, std::io::Error> {
    Ok(CmdOutput {
        success: false,
        stdout: String::new(),
        stderr: stderr.to_string(),
    })
}

#[derive(Default)]
struct RecordingOpener {
    opened: Mutex<Vec<String>>,
}

struct SharedOpener(Arc<RecordingOpener>);

impl UrlOpener for SharedOpener {
    fn open(&self, url: &str) -> Result<(), std::io::Error> {
        self.0.opened.lock().unwrap().push(url.to_string());
        Ok(())
    }
}

#[test]
fn aerospace_status_variants() {
    let ready =
        AerospaceProvider::with_runner(SharedRunner(MockRunner::new(vec![ok_out("dev\n")])));
    let st = ready.status();
    assert_eq!(st.health, ProviderHealth::Ready);
    assert_eq!(st.summary, "connected");
    assert!(st.setup_label.is_none());

    let disabled = AerospaceProvider::with_runner(SharedRunner(MockRunner::new(vec![err_out(
        "AeroSpace server is disabled",
    )])));
    let st = disabled.status();
    assert_eq!(st.health, ProviderHealth::NeedsSetup);
    assert_eq!(st.summary, "server disabled");
    assert_eq!(st.setup_label.as_deref(), Some("Enable server"));

    let missing = AerospaceProvider::with_runner(SharedRunner(MockRunner::new(vec![Err(
        std::io::Error::new(std::io::ErrorKind::NotFound, "not found"),
    )])));
    let st = missing.status();
    assert_eq!(st.health, ProviderHealth::Unavailable);
    assert_eq!(st.summary, "not installed");
    assert!(st.setup_label.is_none());
}

#[test]
fn aerospace_capture_scene_dedupes_and_puts_focused_last() {
    let provider = AerospaceProvider::with_runner(SharedRunner(MockRunner::new(vec![
        ok_out("1\n2\n1\n3\n"),
        ok_out("2\n"),
    ])));

    let captured = provider.capture(CaptureScope::Scene).unwrap();
    assert_eq!(
        captured.target,
        Target::AerospaceScene {
            workspaces: vec!["1".into(), "3".into(), "2".into()]
        }
    );
    assert_eq!(captured.suggested_title, "1 · 3 · 2");
    assert_eq!(captured.badge.glyph.as_deref(), Some("⧉ 3"));
    assert_eq!(captured.badge.label, "1 · 3 · 2");
}

#[test]
fn aerospace_capture_focused_workspace() {
    let provider =
        AerospaceProvider::with_runner(SharedRunner(MockRunner::new(vec![ok_out("notes\n")])));
    let captured = provider.capture(CaptureScope::Focused).unwrap();
    assert_eq!(
        captured.target,
        Target::AerospaceWorkspace {
            workspace: "notes".into()
        }
    );
    assert_eq!(captured.suggested_title, "notes");
    assert_eq!(captured.badge.glyph.as_deref(), Some("▭"));
}

#[test]
fn aerospace_jump_workspace_and_window_respect_jump_mode() {
    let runner = MockRunner::new(vec![ok_out(""), ok_out(""), ok_out("")]);
    let provider = AerospaceProvider::with_runner(SharedRunner(Arc::clone(&runner)));

    let ws_target = Target::AerospaceWorkspace {
        workspace: "dev".into(),
    };
    provider
        .jump(
            &ws_target,
            &JumpOptions {
                mode: JumpMode::Workspace,
            },
        )
        .unwrap();
    provider
        .jump(
            &ws_target,
            &JumpOptions {
                mode: JumpMode::Summon,
            },
        )
        .unwrap();
    provider
        .jump(
            &Target::AerospaceWindow {
                window_id: "99".into(),
            },
            &JumpOptions::default(),
        )
        .unwrap();

    assert_eq!(
        runner.calls(),
        vec![
            vec!["workspace", "dev"],
            vec!["summon-workspace", "dev"],
            vec!["focus", "--window-id", "99"],
        ]
    );
}

#[test]
fn collapse_scene_on_fewer_monitors_avoids_flicker_and_lands_on_focused() {
    // Original 3-monitor scene: ["A", "B", "C"] where "C" was focused.
    let scene = vec!["A".into(), "B".into(), "C".into()];

    // All on distinct monitors -> unchanged.
    let distinct = HashMap::from([
        ("A".into(), "1".into()),
        ("B".into(), "2".into()),
        ("C".into(), "3".into()),
    ]);
    assert_eq!(
        collapse_scene_by_monitor(&scene, Some(&distinct)),
        vec!["A", "B", "C"]
    );

    // Unplugged to 1 monitor -> collapses to just focused "C".
    let single = HashMap::from([
        ("A".into(), "1".into()),
        ("B".into(), "1".into()),
        ("C".into(), "1".into()),
    ]);
    assert_eq!(collapse_scene_by_monitor(&scene, Some(&single)), vec!["C"]);

    // 2 monitors: A & C share monitor 1, B is on monitor 2 -> ["B", "C"] (C stays last!).
    let two = HashMap::from([
        ("A".into(), "1".into()),
        ("B".into(), "2".into()),
        ("C".into(), "1".into()),
    ]);
    assert_eq!(
        collapse_scene_by_monitor(&scene, Some(&two)),
        vec!["B", "C"]
    );

    // Unknown workspace gets its own bucket and is preserved.
    let partial = HashMap::from([("A".into(), "1".into()), ("C".into(), "1".into())]);
    assert_eq!(
        collapse_scene_by_monitor(&scene, Some(&partial)),
        vec!["B", "C"]
    );

    // Failed monitor map query -> fall back to replaying all.
    assert_eq!(collapse_scene_by_monitor(&scene, None), vec!["A", "B", "C"]);
}

#[test]
fn aerospace_focus_scene_executes_collapsed_plan() {
    let inner = MockRunner::new(vec![
        // workspace_monitors query: A and C share monitor 1, B is on monitor 2
        ok_out("A|1\nB|2\nC|1\n"),
        ok_out(""),
        ok_out(""),
    ]);
    let provider = AerospaceProvider::with_runner(SharedRunner(Arc::clone(&inner)));

    provider
        .jump(
            &Target::AerospaceScene {
                workspaces: vec!["A".into(), "B".into(), "C".into()],
            },
            &JumpOptions::default(),
        )
        .unwrap();

    let calls = inner.calls();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[1], vec!["workspace", "B"]);
    assert_eq!(calls[2], vec!["workspace", "C"]);
}

#[test]
fn aerospace_scene_reports_earlier_failure_after_focusing_final_workspace() {
    let inner = MockRunner::new(vec![
        ok_out("A|1\nB|2\n"),
        err_out("workspace A is unavailable"),
        ok_out(""),
    ]);
    let provider = AerospaceProvider::with_runner(SharedRunner(Arc::clone(&inner)));

    let result = provider.focus_scene(&["A".into(), "B".into()]);

    assert_eq!(inner.calls().last().unwrap(), &vec!["workspace", "B"]);
    assert!(result.is_err(), "a partial restore should report an error");
}

#[test]
fn aerospace_rejects_zero_window_id_before_running_command() {
    let inner = MockRunner::new(vec![ok_out("")]);
    let provider = AerospaceProvider::with_runner(SharedRunner(Arc::clone(&inner)));

    let result = provider.jump(
        &Target::AerospaceWindow {
            window_id: "0".into(),
        },
        &JumpOptions::default(),
    );

    assert!(matches!(result, Err(ProviderError::InvalidTarget(_))));
    assert!(inner.calls().is_empty());
}

#[test]
fn aerospace_setup_and_empty_scene_error() {
    let inner = MockRunner::new(vec![ok_out("")]);
    let provider = AerospaceProvider::with_runner(SharedRunner(Arc::clone(&inner)));
    provider.setup().unwrap();
    assert_eq!(inner.calls(), vec![vec!["enable", "on"]]);

    let err = provider
        .jump(
            &Target::AerospaceScene { workspaces: vec![] },
            &JumpOptions::default(),
        )
        .unwrap_err();
    assert!(matches!(err, ProviderError::InvalidTarget(_)));
}

#[test]
fn url_provider_validates_schemes_and_blocks_injection() {
    assert!(validate_http_url("https://github.com/EternalRecursion121/task-stack").is_ok());
    assert!(validate_http_url("http://localhost:1420/test").is_ok());

    let rejected = [
        "",
        "   ",
        "-a Calculator",
        "/Applications/Calculator.app",
        "/tmp/evil.command",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "ssh://user@host",
        "http:///no-host",
    ];
    for bad in rejected {
        assert!(
            validate_http_url(bad).is_err(),
            "expected URL '{bad}' to be rejected"
        );
    }
}

#[test]
fn url_provider_opens_valid_url_and_describes_badge() {
    let opener = Arc::new(RecordingOpener::default());
    let mut registry = ProviderRegistry::new();
    registry.register(Box::new(UrlProvider::with_opener(SharedOpener(
        Arc::clone(&opener),
    ))));

    let target = Target::Url {
        url: "https://example.com/docs/intro".into(),
    };
    registry.jump(&target, &JumpOptions::default()).unwrap();
    assert_eq!(
        *opener.opened.lock().unwrap(),
        vec!["https://example.com/docs/intro"]
    );

    let badge = registry.describe(&target);
    assert_eq!(badge.glyph.as_deref(), Some("↗"));
    assert_eq!(badge.label, "example.com/docs/intro");
    assert_eq!(
        badge.tooltip.as_deref(),
        Some("https://example.com/docs/intro")
    );

    // Reject malicious target via registry as well.
    let bad = Target::Url {
        url: "file:///tmp/evil.command".into(),
    };
    assert!(matches!(
        registry.jump(&bad, &JumpOptions::default()),
        Err(ProviderError::InvalidTarget(_))
    ));
}

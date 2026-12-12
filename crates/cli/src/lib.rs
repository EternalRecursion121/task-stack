use std::io::Write;

use task_stack_core::{
    parse_quick_add, CaptureScope, JumpOptions, ProviderRegistry, Store, Target, TaskState,
    TaskView,
};
use task_stack_providers::{validate_http_url, validate_workspace_name, MAX_SCENE_WORKSPACES};

pub const USAGE: &str = "\
task-stack — CLI for task-stack

USAGE:
    task-stack [--db <path>] <command> [args...]

COMMANDS:
    ls [--all] [--json]                         List active tasks (or all with --all)
    add [title...] [options]                    Add a task (#tag sets project)
        --project <name>                        Explicit project tag
        --url <http(s)://...>                   Bind an http/https URL target
        --workspace <name>                      Bind a single AeroSpace workspace
        --scene <w1,w2,...>                     Bind a multi-monitor AeroSpace scene
        --capture [scene|focused]               Capture current context from provider
        --json                                  Print created task as JSON
    done <id-or-prefix>                         Mark a task done
    reopen <id-or-prefix>                       Reopen a done task
    defer <id-or-prefix>                        Drop an active task to the bottom
    rename <id-or-prefix> <title...>            Rename a task
    rm <id-or-prefix>                           Delete a task
    jump <id-or-prefix>                         Jump to a task's bound target
    providers [--json]                          Show jump/capture provider status
    settings [--json]                           Show current settings
    help                                        Show this help message

ENVIRONMENT:
    TASK_STACK_DB                               Override database path (~/.task-stack/state.db)
";

/// Extract optional leading `--db <path>` flag, returning `(db_override, remaining_args)`.
pub fn extract_db_flag(args: &[String]) -> Result<(Option<String>, Vec<String>), String> {
    let mut db = None;
    let mut rest = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--db" {
            let val = args
                .get(i + 1)
                .ok_or_else(|| "--db requires a path argument".to_string())?;
            db = Some(val.clone());
            i += 2;
        } else if let Some(val) = args[i].strip_prefix("--db=") {
            db = Some(val.to_string());
            i += 1;
        } else {
            rest.push(args[i].clone());
            i += 1;
        }
    }
    Ok((db, rest))
}

/// Run a CLI command against an opened `Store` and `ProviderRegistry`.
pub fn run<W: Write>(
    args: &[String],
    store: &mut Store,
    registry: &ProviderRegistry,
    out: &mut W,
) -> Result<(), String> {
    let Some((cmd, rest)) = args.split_first() else {
        write!(out, "{USAGE}").map_err(|e| e.to_string())?;
        return Ok(());
    };

    match cmd.as_str() {
        "help" | "-h" | "--help" => {
            write!(out, "{USAGE}").map_err(|e| e.to_string())?;
            Ok(())
        }
        "ls" | "list" => cmd_ls(rest, store, registry, out),
        "add" => cmd_add(rest, store, registry, out),
        "done" | "complete" => cmd_set_state(rest, store, TaskState::Done, out),
        "reopen" => cmd_set_state(rest, store, TaskState::Active, out),
        "defer" => cmd_defer(rest, store, out),
        "rename" => cmd_rename(rest, store, out),
        "rm" | "delete" => cmd_rm(rest, store, out),
        "jump" => cmd_jump(rest, store, registry),
        "providers" => cmd_providers(rest, registry, out),
        "settings" => cmd_settings(rest, store, out),
        other => Err(format!("unknown command '{other}'. Run `task-stack help`.")),
    }
}

fn cmd_ls<W: Write>(
    args: &[String],
    store: &Store,
    registry: &ProviderRegistry,
    out: &mut W,
) -> Result<(), String> {
    let mut show_all = false;
    let mut as_json = false;
    for arg in args {
        match arg.as_str() {
            "--all" | "-a" => show_all = true,
            "--json" => as_json = true,
            other => return Err(format!("unknown flag for ls: {other}")),
        }
    }

    let tasks: Vec<TaskView> = registry
        .resolve_tasks(store.list_tasks().map_err(|e| e.to_string())?)
        .into_iter()
        .filter(|t| show_all || t.task.state == TaskState::Active)
        .collect();

    if as_json {
        let json = serde_json::to_string_pretty(&tasks).map_err(|e| e.to_string())?;
        writeln!(out, "{json}").map_err(|e| e.to_string())?;
        return Ok(());
    }

    if tasks.is_empty() {
        writeln!(out, "No tasks.").map_err(|e| e.to_string())?;
        return Ok(());
    }

    for tv in &tasks {
        let short_id: String = tv.task.id.chars().take(8).collect();
        let dot = match tv.task.state {
            TaskState::Active => "●",
            TaskState::Done => "○",
        };
        let proj = tv
            .task
            .project
            .as_deref()
            .map(|p| format!(" #{p}"))
            .unwrap_or_default();
        let badge = tv
            .badge
            .as_ref()
            .map(|b| match &b.glyph {
                Some(g) => format!("  [{g}] {}", b.label),
                None => format!("  → {}", b.label),
            })
            .unwrap_or_default();
        writeln!(out, "{short_id} {dot} {}{proj}{badge}", tv.task.title)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn cmd_add<W: Write>(
    args: &[String],
    store: &Store,
    registry: &ProviderRegistry,
    out: &mut W,
) -> Result<(), String> {
    let mut title_parts: Vec<String> = Vec::new();
    let mut explicit_project: Option<String> = None;
    let mut target: Option<Target> = None;
    let mut capture_scope: Option<CaptureScope> = None;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--project" | "-p" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--project requires a value".to_string())?;
                explicit_project = Some(val.trim_start_matches('#').to_string());
                i += 2;
            }
            "--url" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--url requires a URL".to_string())?;
                let parsed = validate_http_url(val).map_err(|e| e.to_string())?;
                target = Some(Target::Url {
                    url: parsed.to_string(),
                });
                i += 2;
            }
            "--workspace" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--workspace requires a workspace name".to_string())?;
                validate_workspace_name(val).map_err(|e| e.to_string())?;
                target = Some(Target::AerospaceWorkspace {
                    workspace: val.clone(),
                });
                i += 2;
            }
            "--scene" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "--scene requires comma-separated workspaces".to_string())?;
                let workspaces: Vec<String> = val
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if workspaces.is_empty() {
                    return Err("--scene requires at least one workspace".to_string());
                }
                if workspaces.len() > MAX_SCENE_WORKSPACES {
                    return Err(format!(
                        "--scene cannot exceed {MAX_SCENE_WORKSPACES} workspaces"
                    ));
                }
                for ws in &workspaces {
                    validate_workspace_name(ws).map_err(|e| e.to_string())?;
                }
                target = Some(Target::AerospaceScene { workspaces });
                i += 2;
            }
            "--capture" => {
                let scope = match args.get(i + 1).map(String::as_str) {
                    Some("scene") => {
                        i += 2;
                        CaptureScope::Scene
                    }
                    Some("focused") | Some("workspace") => {
                        i += 2;
                        CaptureScope::Focused
                    }
                    _ => {
                        i += 1;
                        CaptureScope::Scene
                    }
                };
                capture_scope = Some(scope);
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag for add: {other}"));
            }
            word => {
                title_parts.push(word.to_string());
                i += 1;
            }
        }
    }

    let mut suggested_title = None;
    if let Some(scope) = capture_scope {
        let captured = registry.capture(None, scope).map_err(|e| e.to_string())?;
        target = Some(captured.target);
        suggested_title = Some(captured.suggested_title);
    }

    let raw_title = title_parts.join(" ");
    let (title, parsed_project) = match parse_quick_add(&raw_title) {
        Some(pair) => pair,
        None => match suggested_title {
            Some(t) => (t, None),
            None => return Err("add requires a title (or --capture)".to_string()),
        },
    };
    let project = explicit_project.or(parsed_project);

    let created = store
        .create_task(&title, project, target)
        .map_err(|e| e.to_string())?;
    let view = registry.resolve_task(created);

    if as_json {
        let json = serde_json::to_string_pretty(&view).map_err(|e| e.to_string())?;
        writeln!(out, "{json}").map_err(|e| e.to_string())?;
    } else {
        let short_id: String = view.task.id.chars().take(8).collect();
        writeln!(out, "Added {short_id}: {}", view.task.title).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn cmd_set_state<W: Write>(
    args: &[String],
    store: &Store,
    state: TaskState,
    out: &mut W,
) -> Result<(), String> {
    let id_arg = args
        .first()
        .ok_or_else(|| format!("{} requires a task id", state.as_str()))?;
    let id = store.resolve_task_id(id_arg).map_err(|e| e.to_string())?;
    let task = store.set_state(&id, state).map_err(|e| e.to_string())?;
    let short_id: String = task.id.chars().take(8).collect();
    writeln!(out, "{short_id} -> {}: {}", state.as_str(), task.title).map_err(|e| e.to_string())?;
    Ok(())
}

fn cmd_defer<W: Write>(args: &[String], store: &mut Store, out: &mut W) -> Result<(), String> {
    let id_arg = args
        .first()
        .ok_or_else(|| "defer requires a task id".to_string())?;
    let id = store.resolve_task_id(id_arg).map_err(|e| e.to_string())?;
    let task = store.defer_task(&id).map_err(|e| e.to_string())?;
    let short_id: String = task.id.chars().take(8).collect();
    writeln!(out, "Deferred {short_id}: {}", task.title).map_err(|e| e.to_string())?;
    Ok(())
}

fn cmd_rename<W: Write>(args: &[String], store: &Store, out: &mut W) -> Result<(), String> {
    if args.len() < 2 {
        return Err("rename requires <id-or-prefix> <new-title>".to_string());
    }
    let id = store.resolve_task_id(&args[0]).map_err(|e| e.to_string())?;
    let existing = store.get_task(&id).map_err(|e| e.to_string())?;
    let raw = args[1..].join(" ");
    let (title, parsed_project) =
        parse_quick_add(&raw).ok_or_else(|| "new title cannot be empty".to_string())?;
    let project = parsed_project.or(existing.project);
    let updated = store
        .update_title(&id, &title, project)
        .map_err(|e| e.to_string())?;
    let short_id: String = updated.id.chars().take(8).collect();
    writeln!(out, "Renamed {short_id}: {}", updated.title).map_err(|e| e.to_string())?;
    Ok(())
}

fn cmd_rm<W: Write>(args: &[String], store: &Store, out: &mut W) -> Result<(), String> {
    let id_arg = args
        .first()
        .ok_or_else(|| "rm requires a task id".to_string())?;
    let id = store.resolve_task_id(id_arg).map_err(|e| e.to_string())?;
    store.delete_task(&id).map_err(|e| e.to_string())?;
    let short_id: String = id.chars().take(8).collect();
    writeln!(out, "Deleted {short_id}").map_err(|e| e.to_string())?;
    Ok(())
}

fn cmd_jump(args: &[String], store: &Store, registry: &ProviderRegistry) -> Result<(), String> {
    let id_arg = args
        .first()
        .ok_or_else(|| "jump requires a task id".to_string())?;
    let id = store.resolve_task_id(id_arg).map_err(|e| e.to_string())?;
    let task = store.get_task(&id).map_err(|e| e.to_string())?;
    let Some(target) = task.target else {
        return Err(format!("task '{}' has no bound target", task.title));
    };
    let settings = store.get_settings().map_err(|e| e.to_string())?;
    registry
        .jump(
            &target,
            &JumpOptions {
                mode: settings.jump_mode,
            },
        )
        .map_err(|e| e.to_string())
}

fn cmd_providers<W: Write>(
    args: &[String],
    registry: &ProviderRegistry,
    out: &mut W,
) -> Result<(), String> {
    let as_json = args.iter().any(|a| a == "--json");
    let infos = registry.infos();
    if as_json {
        let json = serde_json::to_string_pretty(&infos).map_err(|e| e.to_string())?;
        writeln!(out, "{json}").map_err(|e| e.to_string())?;
        return Ok(());
    }
    for info in &infos {
        writeln!(out, "{:<12} {}", info.name, info.status.summary).map_err(|e| e.to_string())?;
        if let Some(msg) = &info.status.message {
            writeln!(out, "             {msg}").map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn cmd_settings<W: Write>(args: &[String], store: &Store, out: &mut W) -> Result<(), String> {
    let as_json = args.iter().any(|a| a == "--json");
    let settings = store.get_settings().map_err(|e| e.to_string())?;
    if as_json {
        let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
        writeln!(out, "{json}").map_err(|e| e.to_string())?;
        return Ok(());
    }
    writeln!(out, "corner        {}", settings.corner.as_str()).map_err(|e| e.to_string())?;
    writeln!(out, "jump_mode     {}", settings.jump_mode.as_str()).map_err(|e| e.to_string())?;
    writeln!(out, "auto_collapse {}", settings.auto_collapse).map_err(|e| e.to_string())?;
    for (action, binding) in &settings.hotkeys {
        writeln!(out, "hotkey.{:<17} {}", format!("{action:?}"), binding)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

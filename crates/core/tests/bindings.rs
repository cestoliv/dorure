//! Writes the bindings as the apps do, and checks the names that the apps use.

#![allow(clippy::unwrap_used)]

use std::{fs, path::Path, process::Command};

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The code of all the files, without the marks that Kotlin puts around names.
fn read(dir: &Path, extension: &str) -> String {
    let mut text = String::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            text += &read(&path, extension);
        } else if path.extension().is_some_and(|found| found == extension) {
            text += &fs::read_to_string(path).unwrap().replace('`', "");
        }
    }
    text
}

/// The names of the types at the top level.
fn types(code: &str) -> Vec<&str> {
    code.lines()
        .filter(|line| line.starts_with(char::is_alphabetic))
        .filter_map(|line| {
            let mut words = line.split(|c: char| !c.is_alphanumeric() && c != '_');
            words.find(|word| {
                [
                    "class",
                    "struct",
                    "enum",
                    "protocol",
                    "interface",
                    "object",
                    "typealias",
                ]
                .contains(word)
            })?;
            words.find(|word| !["class", ""].contains(word))
        })
        .collect()
}

/// All that `Client` exports, except its constructor. Kotlin and Swift write the names the same way.
const METHODS: [&str; 43] = [
    "addTask",
    "board",
    "bots",
    "closeTask",
    "comments",
    "createComment",
    "createLabel",
    "createLink",
    "createProject",
    "createTask",
    "deleteComment",
    "deleteLabel",
    "deleteLink",
    "deleteProject",
    "deleteTask",
    "dismissRejection",
    "editComment",
    "editLabel",
    "editProject",
    "editTask",
    "isBroken",
    "isOffline",
    "labels",
    "links",
    "me",
    "members",
    "pendingCount",
    "project",
    "projects",
    "rejections",
    "run",
    "scheduleTasks",
    "search",
    "signOut",
    "stop",
    "subscribe",
    "sync",
    "task",
    "taskList",
    "tasks",
    "unsubscribe",
    "wake",
    "workspaces",
];

/// The functions of the interface that starts with `head`, sorted.
fn methods<'a>(code: &'a str, head: &str, keyword: &str) -> Vec<&'a str> {
    let (_, body) = code.split_once(head).unwrap();
    let (body, _) = body.split_once("\n}").unwrap();
    let mut names: Vec<_> = body
        .lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let line = line.strip_prefix("suspend ").unwrap_or(line);
            Some(line.strip_prefix(keyword)?.split_once('(')?.0)
        })
        .collect();
    names.sort_unstable();
    names
}

#[test]
#[allow(clippy::too_many_lines)]
fn the_apps_get_the_names_they_use() {
    let temp = tempfile::tempdir().unwrap();
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("bindings");
    run(Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["rustc", "--locked", "--lib", "--features", "uniffi"])
        .args(["--crate-type", "staticlib", "--target-dir"])
        .arg(&target));
    let library = target.join("debug/libdorure_core.a");
    let (swift, kotlin) = (temp.path().join("swift"), temp.path().join("kotlin"));
    run(Command::new(env!("CARGO_BIN_EXE_uniffi-bindgen-swift"))
        .args(["--swift-sources", "--headers", "--modulemap"])
        .args(["--module-name", "DorureCoreFFI"])
        .args(["--modulemap-filename", "module.modulemap"])
        .args([&library, &swift]));
    run(Command::new(env!("CARGO_BIN_EXE_uniffi-bindgen"))
        .args([
            "generate",
            "--language",
            "kotlin",
            "--no-format",
            "--out-dir",
        ])
        .args([&kotlin, &library]));

    let map = fs::read_to_string(swift.join("module.modulemap")).unwrap();
    assert!(map.contains("module DorureCoreFFI {"), "{map}");
    let (swift, kotlin) = (read(&swift, "swift"), read(&kotlin, "kt"));
    for (code, error) in [(&swift, "CoreError"), (&kotlin, "CoreException")] {
        let types = types(code);
        for name in [
            "Client",
            "Listener",
            "Change",
            "Item",
            "TaskQuery",
            "TaskEdit",
            "ProjectEdit",
            "LabelEdit",
            "Spot",
            "TaskPlace",
            "TaskFilter",
            "TaskList",
            "TaskRow",
            "FilterCounts",
            "BoardColumn",
            "DropTarget",
            "Undo",
            "SearchHit",
            "Rejected",
            "Session",
            "InvitationLink",
            "User",
            "TodoTask",
            "TaskLabel",
            "QuickAddContext",
            "Uuid",
            "CivilDate",
            "CivilTime",
            "CivilDateTime",
            "Timestamp",
            error,
        ] {
            assert!(types.contains(&name), "{name} is not in {types:?}");
        }
        // They hide a type of the platform.
        for name in ["Task", "Label", "Error", "Exception", "Context", "Date"] {
            assert!(!types.contains(&name), "{name}");
        }
    }
    assert_eq!(methods(&swift, "protocol ClientProtocol", "func "), METHODS);
    assert_eq!(
        methods(&kotlin, "interface ClientInterface", "fun "),
        METHODS
    );
    for signature in [
        "public static func open(path: String, serverUrl: String, token: String)throws",
        "func run()async throws",
        "func signOut()async throws",
        "func isBroken() -> Bool",
        "func isOffline() -> Bool",
        "func parseInvitation(link: String)throws",
        "func signIn(serverUrl: String, email: String, password: String, deviceName: String)async throws",
        "func signUp(invitation: InvitationLink, displayName: String, password: String)async throws",
        "func join(invitation: InvitationLink, email: String, password: String, deviceName: String)async throws",
        "func forgotPassword(serverUrl: String, email: String)async throws",
        "func parseQuickAdd(input: String, context: QuickAddContext)throws",
        "func rebasePlain(plain: [Span], old: String, new: String)",
        "func dropTarget(rows: [TaskRow], id: Uuid, after: Uuid?, depth: Int32) -> DropTarget?",
        "func canBecome(from: Status, to: Status) -> Bool",
    ] {
        assert!(swift.contains(signature), "{signature}");
    }
    for signature in [
        "fun open(path: kotlin.String, serverUrl: kotlin.String, token: kotlin.String)",
        "suspend fun run()",
        "suspend fun signOut()",
        "fun isBroken(): kotlin.Boolean",
        "fun isOffline(): kotlin.Boolean",
        "fun parseInvitation(link: kotlin.String)",
        "suspend fun signIn(serverUrl: kotlin.String, email: kotlin.String, password: kotlin.String, deviceName: kotlin.String)",
        "suspend fun signUp(invitation: InvitationLink, displayName: kotlin.String, password: kotlin.String)",
        "suspend fun join(invitation: InvitationLink, email: kotlin.String, password: kotlin.String, deviceName: kotlin.String)",
        "suspend fun forgotPassword(serverUrl: kotlin.String, email: kotlin.String)",
        "fun parseQuickAdd(input: kotlin.String, context: QuickAddContext)",
        "fun rebasePlain(plain: List<Span>, old: kotlin.String, new: kotlin.String)",
        "fun dropTarget(rows: List<TaskRow>, id: Uuid, after: Uuid?, depth: kotlin.Int): DropTarget?",
        "fun canBecome(from: Status, to: Status): kotlin.Boolean",
    ] {
        assert!(kotlin.contains(signature), "{signature}");
    }
}

//! Guarded build (bbudiono/rust-anything, EA#4159): every input that names a command for
//! rust-anything to run on the caller's behalf is refused, so no agent, generator, test suite,
//! or database script runs unless a person types it outside this tool. The workload argv of
//! `profile`, `go`, `bench`, `shadow` and `app record`, and the `build` that `app replay` and
//! `app drift` test, stay: they are the code being ported or its port, given on the command line
//! each time and never saved with the cases, and our rule runs them only inside a container.

use anyhow::{Result, anyhow};
use serde_json::Value;

/// Always true in this build; the execution points check it so the upstream code below each
/// check stays as it was, which keeps rebases on a new upstream tag small.
pub const ENFORCED: bool = true;

/// Text every refusal carries, so callers and tests can tell it from any other error.
pub const MARK: &str = "disabled in this guarded build";

/// The refusal for one input.
pub fn refuse(what: &str) -> anyhow::Error {
    anyhow!(
        "{what} is {MARK} (bbudiono/rust-anything, EA#4159): it would run a command for you. \
         Port the unit in your own agent session, and run the original only inside a container"
    )
}

/// MCP arguments that carry a command, refused on every tool. `test_command` is refused where it
/// would run (`from_tests::capture`), after every other argument is read, so a call with a bad
/// argument still gets that argument's own error.
const MCP_KEYS: &[&str] = &["agent", "generator", "db_reset", "db_dump"];

/// Refuses an MCP tools/call whose arguments carry a command. A value of the wrong type is left
/// to the tool, which refuses it with its own message.
pub fn check_mcp(name: &str, args: &Value) -> Result<()> {
    for key in MCP_KEYS {
        if args[*key].is_string() {
            return Err(refuse(&format!("`{key}`")));
        }
    }
    let _ = name;
    Ok(())
}

fn flag(arg: &str, name: &str) -> bool {
    arg == name
        || arg
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('='))
}

/// Refuses a command line that would make rust-anything run a command or edit agent configs.
/// `argv[0]` is the program; `setup` is allowed only with `--dry-run` or for its help.
pub fn check_argv(argv: &[String]) -> Result<()> {
    let args = argv.get(1..).unwrap_or_default();
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .take_while(|a| *a != "--")
        .collect();
    // Any position, not just the first word: a global option such as `-C dir` may come first.
    let has = |w: &str| words.contains(&w);
    let has_flag = |name: &str| words.iter().any(|a| flag(a, name));
    for name in ["--generator", "--test-command", "--db-reset", "--db-dump"] {
        if has_flag(name) {
            return Err(refuse(&format!("`{name}`")));
        }
    }
    if has("go") && has_flag("--agent") {
        return Err(refuse("`go --agent`"));
    }
    if has("setup") && !(has("--dry-run") || has("--help") || has("-h")) {
        return Err(refuse("`setup`"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn argv(line: &str) -> Vec<String> {
        std::iter::once("rust-anything")
            .chain(line.split_whitespace())
            .map(str::to_string)
            .collect()
    }

    fn refused(r: Result<()>) -> bool {
        r.is_err_and(|e| e.to_string().contains(MARK))
    }

    #[test]
    fn cli_refuses_every_command_carrying_flag() {
        for line in [
            "go --agent claude -- python3 app.py",
            "go --agent=codex -- python3 app.py",
            "go -C x --agent my-agent -- node a.js",
            "fuzz rust/m --generator ./gen.sh",
            "fuzz rust/m --generator=./gen.sh",
            "record rust/m --test-command pytest",
            "app record --db-reset ./reset.sh -- python3 cli.py",
            "app record --db-dump=dump.sh -- python3 cli.py",
            "setup",
            "setup --agent claude",
            "setup --agent claude --remove",
        ] {
            assert!(refused(check_argv(&argv(line))), "not refused: {line}");
        }
    }

    #[test]
    fn cli_allows_the_rest() {
        for line in [
            "setup --dry-run",
            "setup --help",
            "app replay --build ./mybin",
            "app drift --build=./mybin",
            "go -- python3 app.py",
            "go -- python3 app.py --agent claude",
            "gate rust/m --json --held-out-cases 0",
            "doctor",
            "mcp",
            "app replay",
            "record rust/m",
        ] {
            assert!(check_argv(&argv(line)).is_ok(), "refused: {line}");
        }
    }

    #[test]
    fn mcp_refuses_command_arguments() {
        for (tool, args) in [
            (
                "go",
                json!({ "root": ".", "command": ["x"], "agent": "claude" }),
            ),
            ("fuzz", json!({ "crate": ".", "generator": "./gen.sh" })),
            (
                "app_record",
                json!({ "repo": ".", "run": ["x"], "db_reset": "r" }),
            ),
            (
                "app_record",
                json!({ "repo": ".", "run": ["x"], "db_dump": "d" }),
            ),
        ] {
            assert!(
                refused(check_mcp(tool, &args)),
                "not refused: {tool} {args}"
            );
        }
    }

    #[test]
    fn execution_points_refuse_even_past_the_front_door() {
        let e = crate::go::agent_command("claude").unwrap_err().to_string();
        assert!(e.contains(MARK), "{e}");
        let Err(e) = crate::from_tests::capture(std::path::Path::new("."), &["true".to_string()])
        else {
            panic!("capture ran a test command");
        };
        assert!(e.to_string().contains(MARK), "{e}");
    }

    #[test]
    fn mcp_allows_the_rest() {
        assert!(check_mcp("go", &json!({ "root": ".", "command": ["x"] })).is_ok());
        assert!(check_mcp("build", &json!({ "crate": "." })).is_ok());
        assert!(check_mcp("gate", &json!({ "crate": "." })).is_ok());
        assert!(check_mcp("app_replay", &json!({ "repo": ".", "build": "./b" })).is_ok());
        // Wrong types and test_command reach the tool, which refuses them later.
        assert!(check_mcp("app_replay", &json!({ "repo": ".", "agent": 5 })).is_ok());
        assert!(check_mcp("record", &json!({ "crate": ".", "test_command": ["x"] })).is_ok());
    }

    #[test]
    fn the_skill_says_port_in_your_own_session_and_never_headless() {
        // goal_ecosystem_rust_anything requirement 5: the skill an agent reads (and doctor
        // compares byte-for-byte) carries the guarded build's duties, not upstream's.
        let skill = include_str!("../skills/rust-anything/SKILL.md");
        for phrase in [
            "Port in your own session",
            "Never drive Claude or Codex headless",
            "`claude -p`",
            "never run `rust-anything setup`",
            "bbudiono/rust-anything",
        ] {
            assert!(skill.contains(phrase), "SKILL.md lacks {phrase:?}");
        }
        assert!(
            !skill.contains("cargo install rust-anything`"),
            "SKILL.md still installs upstream"
        );
        let whole = include_str!("../skills/rust-anything/whole-app.md");
        assert!(whole.contains("this guarded build refuses `--db-reset` and `--db-dump`"));
    }

    #[test]
    fn the_skill_description_fits_the_fleet_catalog_cap() {
        // repo_ecosystem_agents skill_validate.py DESC_MAX = 300 (P0.9): every CLI loads every
        // skill's description, so the fleet caps it; doctor needs this copy byte-identical.
        let skill = include_str!("../skills/rust-anything/SKILL.md");
        let line = skill
            .lines()
            .find(|l| l.starts_with("description: "))
            .unwrap();
        let description = &line["description: ".len()..];
        assert!(description.len() <= 300, "{} chars", description.len());
        assert!(description.contains("Use when"));
    }
}

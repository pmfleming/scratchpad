use super::{StartupAction, StartupOpenTarget, StartupOptions};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub(super) fn parse_startup_action<I, T>(args: I) -> StartupAction
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let mut parser = StartupActionParser::default();

    for raw_arg in args {
        match parser.parse_argument(raw_arg.into()) {
            Ok(ParseDirective::Continue) => {}
            Ok(ParseDirective::Help) => return StartupAction::Help,
            Ok(ParseDirective::Version) => return StartupAction::Version,
            Err(error) => return invalid_startup_action(error),
        }
    }

    parser.finish()
}

fn invalid_startup_action(message: impl Into<String>) -> StartupAction {
    StartupAction::Run(StartupOptions {
        startup_notice: Some(message.into()),
        ..Default::default()
    })
}

fn is_help_switch(arg: &str) -> bool {
    equals_switch(arg, "/help") || equals_switch(arg, "/?") || matches!(arg, "--help" | "-h")
}

fn is_version_switch(arg: &str) -> bool {
    equals_switch(arg, "/version") || matches!(arg, "--version" | "-V")
}

fn equals_switch(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn strip_switch_prefix<'a>(arg: &'a str, prefix: &str) -> Option<&'a str> {
    let prefix_end = prefix.len();
    arg.get(..prefix_end)
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(prefix))
        .then(|| &arg[prefix_end..])
}

#[derive(Default)]
struct StartupActionParser {
    options: StartupOptions,
    requested_clean: bool,
    workspace_target_switch: Option<WorkspaceTargetSwitch>,
    /// After `--`, every argument is a file.
    files_only: bool,
}

enum ParseDirective {
    Continue,
    Help,
    Version,
}

enum ParsedArgument {
    Help,
    Version,
    Switch(StartupSwitch),
    FilesOnly,
    File(PathBuf),
}

enum StartupSwitch {
    Clean,
    WorkspaceTarget(WorkspaceTargetSwitch, StartupOpenTarget),
    Files(Vec<PathBuf>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkspaceTargetSwitch {
    Here,
    AddTo,
}

impl StartupActionParser {
    fn parse_argument(&mut self, raw_arg: OsString) -> Result<ParseDirective, String> {
        let argument = if self.files_only {
            ParsedArgument::File(PathBuf::from(raw_arg))
        } else {
            parse_argument_kind(raw_arg)?
        };
        match argument {
            ParsedArgument::Help => Ok(ParseDirective::Help),
            ParsedArgument::Version => Ok(ParseDirective::Version),
            ParsedArgument::Switch(startup_switch) => {
                self.apply_switch(startup_switch)?;
                Ok(ParseDirective::Continue)
            }
            ParsedArgument::FilesOnly => {
                self.files_only = true;
                Ok(ParseDirective::Continue)
            }
            ParsedArgument::File(path) => {
                self.options.files.push(path);
                Ok(ParseDirective::Continue)
            }
        }
    }

    fn apply_switch(&mut self, startup_switch: StartupSwitch) -> Result<(), String> {
        match startup_switch {
            StartupSwitch::Clean => self.requested_clean = true,
            StartupSwitch::WorkspaceTarget(kind, target) => {
                self.apply_workspace_target_switch(kind, target)?;
            }
            StartupSwitch::Files(mut files) => self.options.files.append(&mut files),
        }
        Ok(())
    }

    fn apply_workspace_target_switch(
        &mut self,
        kind: WorkspaceTargetSwitch,
        target: StartupOpenTarget,
    ) -> Result<(), String> {
        if let Some(existing) = self.workspace_target_switch
            && existing != kind
        {
            return Err(kind.conflict_message());
        }

        self.workspace_target_switch = Some(kind);
        self.options.open_target = StartupOpenTarget::ActiveTab;
        self.options.open_target = target;
        self.options.open_target_explicit = true;
        Ok(())
    }

    fn finish(mut self) -> StartupAction {
        if self.requested_clean {
            self.options.restore_session = false;
            self.options.restore_session_explicit = true;
        }

        if let Err(error) = self.validate_final_state() {
            return invalid_startup_action(error);
        }

        StartupAction::Run(self.options)
    }

    fn validate_final_state(&self) -> Result<(), String> {
        if matches!(
            self.workspace_target_switch,
            Some(WorkspaceTargetSwitch::AddTo)
        ) && self.options.files.is_empty()
        {
            return Err(
                "/addto requires at least one incoming file path or a /files: payload.".to_owned(),
            );
        }

        if self.requested_clean
            && matches!(self.options.open_target, StartupOpenTarget::TabIndex(_))
        {
            return Err(
                "/clean cannot be combined with /addto:index:N because there is no restored tab index to target."
                    .to_owned(),
            );
        }

        Ok(())
    }
}

impl WorkspaceTargetSwitch {
    fn conflict_message(self) -> String {
        match self {
            Self::Here => {
                "/here cannot be combined with /addto. Use one workspace-targeting switch."
                    .to_owned()
            }
            Self::AddTo => {
                "/addto cannot be combined with /here. Use one workspace-targeting switch."
                    .to_owned()
            }
        }
    }
}

fn parse_argument_kind(raw_arg: OsString) -> Result<ParsedArgument, String> {
    let arg = raw_arg.to_string_lossy().into_owned();

    if is_help_switch(&arg) {
        return Ok(ParsedArgument::Help);
    }
    if is_version_switch(&arg) {
        return Ok(ParsedArgument::Version);
    }
    if let Some(startup_switch) = parse_switch(&arg)? {
        return Ok(ParsedArgument::Switch(startup_switch));
    }
    if arg == "--" {
        return Ok(ParsedArgument::FilesOnly);
    }
    if is_unknown_dashed_switch(&arg) {
        return Err(format!(
            "Unknown startup switch: {arg}. Use --help to show supported switches, or put -- before a file name that starts with a dash."
        ));
    }
    if is_unrecognized_switch_argument(&arg) {
        return Err(format!(
            "Unknown startup switch: {arg}. Use /help to show supported switches."
        ));
    }

    Ok(ParsedArgument::File(PathBuf::from(raw_arg)))
}

/// Whether `arg` looks like a switch and names no file.
fn is_unknown_dashed_switch(arg: &str) -> bool {
    arg.len() > 1 && arg.starts_with('-') && !Path::new(arg).exists()
}

fn is_unrecognized_switch_argument(arg: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        arg.starts_with('/')
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = arg;
        false
    }
}

fn parse_switch(arg: &str) -> Result<Option<StartupSwitch>, String> {
    if equals_switch(arg, "/clean") {
        return Ok(Some(StartupSwitch::Clean));
    }
    if equals_switch(arg, "/here") {
        return Ok(Some(StartupSwitch::WorkspaceTarget(
            WorkspaceTargetSwitch::Here,
            StartupOpenTarget::ActiveTab,
        )));
    }
    if equals_switch(arg, "/addto") {
        return Ok(Some(StartupSwitch::WorkspaceTarget(
            WorkspaceTargetSwitch::AddTo,
            StartupOpenTarget::ActiveTab,
        )));
    }
    if let Some(payload) = strip_switch_prefix(arg, "/addto:") {
        return Ok(Some(StartupSwitch::WorkspaceTarget(
            WorkspaceTargetSwitch::AddTo,
            parse_addto_target(payload)?,
        )));
    }
    if let Some(payload) = strip_switch_prefix(arg, "/files:") {
        return Ok(Some(StartupSwitch::Files(parse_file_list(payload)?)));
    }

    Ok(None)
}

fn parse_addto_target(payload: &str) -> Result<StartupOpenTarget, String> {
    if payload.eq_ignore_ascii_case("active") {
        return Ok(StartupOpenTarget::ActiveTab);
    }

    let Some(index_payload) = strip_switch_prefix(payload, "index:") else {
        return Err(
            "Invalid /addto target. Use /addto, /addto:active, or /addto:index:N.".to_owned(),
        );
    };

    let one_based_index = index_payload
        .parse::<usize>()
        .map_err(|_| "Invalid /addto:index:N value. N must be a positive integer.".to_owned())?;

    if one_based_index == 0 {
        return Err("Invalid /addto:index:N value. N must start at 1.".to_owned());
    }

    Ok(StartupOpenTarget::TabIndex(one_based_index - 1))
}

fn parse_file_list(payload: &str) -> Result<Vec<PathBuf>, String> {
    if payload.trim().is_empty() {
        return Err("/files: requires at least one file path.".to_owned());
    }

    let mut entries = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    for ch in payload.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => {
                push_file_list_entry(&mut entries, &current)?;
                current.clear();
            }
            _ => current.push(ch),
        }
    }

    if in_quotes {
        return Err("Malformed /files: list. Quotes must be balanced.".to_owned());
    }

    push_file_list_entry(&mut entries, &current)?;
    Ok(entries)
}

fn push_file_list_entry(entries: &mut Vec<PathBuf>, current: &str) -> Result<(), String> {
    let candidate = current.trim();
    if candidate.is_empty() {
        return Err("Malformed /files: list. Empty file entries are not allowed.".to_owned());
    }

    entries.push(PathBuf::from(candidate));
    Ok(())
}

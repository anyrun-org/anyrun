use std::{convert::Into, fs};

use abi_stable::std_types::{ROption, RString, RVec};
use anyrun_plugin::*;
use fuzzy_matcher::FuzzyMatcher;
use niri_ipc::{self as niri};
use serde::Deserialize;

#[derive(Deserialize)]
struct Config {
    max_entries: usize,
    icon: RString,
    follow_window: bool,
    create_title: RString,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_entries: 2,
            icon: "network-workgroup".into(),
            follow_window: true,
            create_title: "Create new Niri workspace".into(),
        }
    }
}

#[derive(Clone)]
enum Action {
    Focus,
    RenameRequest,
    RenameFromTitle,
    Unname,
    MoveFocusedWindow,
    NewWorkspaceFromTitle,
}

impl From<u64> for Action {
    fn from(value: u64) -> Self {
        match value {
            0 => Self::Focus,
            1 => Self::RenameRequest,
            2 => Self::RenameFromTitle,
            3 => Self::Unname,
            4 => Self::MoveFocusedWindow,
            5 => Self::NewWorkspaceFromTitle,
            _ => unreachable!(),
        }
    }
}

enum Mode {
    /// Search for a workspace or one of the standard actions.
    Search,

    /// Perform the selected action on a workspace.
    Action {
        /// The name of the workspace.
        name: RString,
        /// The workspace ID.
        ws_id: u64,
    },
    /// Read a string from the user and send it to the given action.
    Read {
        /// Prompt prefix.
        prefix: RString,
        /// The action to run.
        action: Action,
        /// The workspace ID to pass to the action.
        ws_id: u64,
    },
}

struct State {
    config: Config,
    socket: niri::socket::Socket,
    mode: Mode,
}

impl State {
    /// Ask Niri to execute an action.
    fn send_action(&mut self, act: niri::Action) {
        if let Err(why) = self.socket.send(niri::Request::Action(act)) {
            eprintln!("[niri-workspace] Error managing workspace: {why}");
        }
    }

    /// Focus a workspace given its ID.
    fn focus_workspace(&mut self, ws_id: u64) {
        self.send_action(niri::Action::FocusWorkspace {
            reference: niri::WorkspaceReferenceArg::Id(ws_id.clone()),
        });
    }

    /// The user selected a menu item.
    fn item_selected(&mut self, sel: Selection) -> HandleResult {
        self.mode = Mode::Search;
        let (Selection::Primary(item) | Selection::Secondary(item)) = &sel;

        match item.id {
            ROption::RSome(ws_id) => {
                if let Selection::Secondary(_) = sel {
                    self.mode = Mode::Action {
                        name: item.title.clone(),
                        ws_id,
                    };
                    HandleResult::Refresh(ItemSource::Exclusive, InputState::Clear)
                } else {
                    self.focus_workspace(ws_id);
                    HandleResult::Close
                }
            }
            ROption::RNone => {
                if item.title == self.config.create_title {
                    self.mode = Mode::Read {
                        prefix: "New workspace name".into(),
                        action: Action::NewWorkspaceFromTitle,
                        ws_id: 0,
                    };
                    HandleResult::Refresh(ItemSource::Exclusive, InputState::Clear)
                } else {
                    HandleResult::Close
                }
            }
        }
    }

    /// The user requested an action to be performed on the given workspace.
    fn action_selected(&mut self, sel: Selection, ws_id: u64) -> HandleResult {
        self.mode = Mode::Search;
        let (Selection::Primary(sel) | Selection::Secondary(sel)) = sel;

        let ROption::RSome(action) = sel.id else {
            return HandleResult::Close;
        };

        match action.into() {
            Action::Focus => {
                self.focus_workspace(ws_id);
                HandleResult::Close
            }
            Action::RenameRequest => {
                self.mode = Mode::Read {
                    prefix: "Rename to".into(),
                    action: Action::RenameFromTitle,
                    ws_id,
                };
                HandleResult::Refresh(ItemSource::Exclusive, InputState::Clear)
            }
            Action::RenameFromTitle => {
                self.send_action(niri::Action::SetWorkspaceName {
                    name: sel.title.into(),
                    workspace: Some(niri::WorkspaceReferenceArg::Id(ws_id.clone())),
                });
                HandleResult::Close
            }
            Action::Unname => {
                self.send_action(niri::Action::UnsetWorkspaceName {
                    reference: Some(niri::WorkspaceReferenceArg::Id(ws_id.clone())),
                });
                HandleResult::Close
            }
            Action::MoveFocusedWindow => {
                self.send_action(niri::Action::MoveWindowToWorkspace {
                    window_id: None, // Focused window.
                    reference: niri::WorkspaceReferenceArg::Id(ws_id.clone()),
                    focus: self.config.follow_window,
                });
                HandleResult::Close
            }
            Action::NewWorkspaceFromTitle => {
                if let Ok(Ok(niri_ipc::Response::Workspaces(workspaces))) =
                    self.socket.send(niri_ipc::Request::Workspaces)
                    && let Some(last_ws) = workspaces.into_iter().max_by_key(|ws| ws.idx)
                {
                    let ws = niri::WorkspaceReferenceArg::Index(last_ws.idx);
                    self.send_action(niri::Action::FocusWorkspace {
                        reference: ws.clone(),
                    });
                    self.send_action(niri::Action::SetWorkspaceName {
                        name: sel.title.into(),
                        workspace: Some(ws),
                    });
                }
                HandleResult::Close
            }
        }
    }
}

#[init]
fn init(config_dir: RString) -> Option<State> {
    let config = match fs::read_to_string(format!("{config_dir}/niri-workspace.ron")) {
        Ok(content) => ron::from_str(&content).unwrap_or_else(|why| {
            eprintln!("[niri-workspace] Failed to parse config: {why}");
            Config::default()
        }),
        Err(why) => {
            eprintln!("[niri-workspace] No config file provided, using default: {why}");
            Config::default()
        }
    };

    let Ok(socket) = niri::socket::Socket::connect() else {
        eprintln!("[niri-workspace] Failed to connect to niri socket");
        return None;
    };

    Some(State {
        config,
        socket,
        mode: Mode::Search,
    })
}

#[info]
fn info() -> PluginInfo {
    PluginInfo {
        name: "niri-workspace".into(),
        icon: "preferences-system-windows".into(),
    }
}

#[get_matches]
fn get_matches(input: RString, state: &mut Option<State>) -> RVec<Match> {
    let Some(state) = state else {
        return RVec::new();
    };

    let matcher = fuzzy_matcher::skim::SkimMatcherV2::default().smart_case();

    match &state.mode {
        Mode::Search => {
            let workspaces = if let Ok(Ok(niri_ipc::Response::Workspaces(workspaces))) =
                state.socket.send(niri_ipc::Request::Workspaces)
            {
                workspaces
                    .into_iter()
                    .map(|ws| (ws.name.unwrap_or_else(|| ws.idx.to_string()), ws.id))
                    .collect::<Vec<_>>()
            } else {
                eprintln!("[niri-workspace] Failed to get workspace list from niri");
                return RVec::new();
            };

            let mut entries = workspaces
                .iter()
                .filter_map(|(name, id)| {
                    let score = matcher.fuzzy_match(name, &input).unwrap_or(0);

                    if score > 0 {
                        Some(((name, id), score))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();

            entries.sort_by(|a, b| b.1.cmp(&a.1));
            entries.truncate(state.config.max_entries);

            let mut matches = entries
                .into_iter()
                .map(|((name, id), _)| Match {
                    title: name.clone().into(),
                    description: ROption::RSome(format!("Focus workspace - {name}").into()),
                    use_pango: false,
                    icon: ROption::RSome(state.config.icon.clone()),
                    id: ROption::RSome(id.clone()),
                })
                .collect::<RVec<_>>();

            if matcher
                .fuzzy_match(&state.config.create_title, &input)
                .unwrap_or(0)
                > 0
            {
                matches.push(Match {
                    title: state.config.create_title.clone(),
                    description: ROption::RNone,
                    use_pango: false,
                    icon: ROption::RSome(state.config.icon.clone()),
                    id: ROption::RNone,
                });
            }

            matches
        }
        Mode::Action { name, .. } => {
            let description = ROption::RSome(format!("Workspace {name}").into());

            vec![
                Match {
                    title: "Focus".into(),
                    description: description.clone(),
                    use_pango: false,
                    icon: ROption::RSome("document-open".into()),
                    id: ROption::RSome(Action::Focus as u64),
                },
                Match {
                    title: "Rename".into(),
                    description: description.clone(),
                    use_pango: false,
                    icon: ROption::RSome("edit-copy".into()),
                    id: ROption::RSome(Action::RenameRequest as u64),
                },
                Match {
                    title: "Unset name".into(),
                    description: description.clone(),
                    use_pango: false,
                    icon: ROption::RSome("edit-copy".into()),
                    id: ROption::RSome(Action::Unname as u64),
                },
                Match {
                    title: "Send focused window".into(),
                    description: description.clone(),
                    use_pango: false,
                    icon: ROption::RSome("edit-copy".into()),
                    id: ROption::RSome(Action::MoveFocusedWindow as u64),
                },
            ]
        }
        .into_iter()
        .filter(|m| input.is_empty() || matcher.fuzzy_match(&m.title, &input).unwrap_or(0) > 0)
        .collect(),
        Mode::Read { prefix, action, .. } => vec![Match {
            title: input.clone(),
            description: ROption::RSome(format!("{prefix}: {input}").into()),
            use_pango: false,
            icon: ROption::RSome("edit-copy".into()),
            id: ROption::RSome(action.clone() as u64),
        }]
        .into(),
    }
}

#[handler]
fn handler(sel: Selection, state: &mut Option<State>) -> HandleResult {
    let Some(state_) = state else {
        return HandleResult::Close;
    };

    match state_.mode {
        Mode::Search => state_.item_selected(sel),
        Mode::Action { ws_id, .. } => state_.action_selected(sel, ws_id),
        Mode::Read { ws_id, .. } => state_.action_selected(sel, ws_id),
    }
}

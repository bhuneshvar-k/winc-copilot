use super::*;

impl App {
    pub(super) fn notify(&mut self, text: &str, error: bool) {
        if !text.trim().is_empty() {
            self.tell(
                "winc/notify",
                json!({"message":short(&format!("Copilot · {text}"),490),
                "level":if error {"error"} else {"info"}}),
            );
        }
    }

    pub(super) fn set_status(&mut self, status: &str, detail: &str) {
        if self.status == status && self.detail == detail {
            return;
        }
        self.status = status.to_owned();
        self.detail = detail.to_owned();
        self.tell(
            "winc/setStatus",
            json!({"id":"connection","text":format!("Copilot · {status}"),
            "tooltip":format!("{detail}\nClick to view connection info, sign in, or sign out")}),
        );
    }

    pub(super) fn account(&mut self) {
        self.start(false);
        let path = self
            .cls
            .process
            .as_ref()
            .map(|s| s.path.display().to_string())
            .unwrap_or_default();
        let enabled = |b| if b { "On" } else { "Off" };
        let modes = format!(
            "Inline {}   ·   Next Edit {}",
            enabled(self.config.inline),
            enabled(self.config.nes)
        );
        self.ask(
            "winc/showPick",
            json!({
                "title":"Account & Suggestions",
                "placeholder":short(&format!("{} · {}",self.status,self.detail),170),
                "items":[
                    {"label":format!("Status · {}",self.status),"detail":short(&self.detail,190)},
                    {"label":"Sign in to GitHub Copilot…","detail":"Use the official GitHub device authorization flow"},
                    {"label":"Sign out of GitHub Copilot…","detail":"Sign out from the language server"},
                    {"label":"Reconnect","detail":"Restart the Copilot language server"},
                    {"label":format!("Server {}",self.cls.version),"detail":short(&path,190)},
                    {"label":"Trigger Inline Completion","detail":"Ctrl+Alt+I"},
                    {"label":"Request Next Edit Suggestion","detail":"Ctrl+Alt+N"},
                    {"label":modes,"detail":"Change in Winc Settings → Plugins → Copilot"}
                ]
            }),
            HostCall::Account,
        );
    }

    fn account_choice(&mut self, index: usize) {
        match index {
            0 => self.notify(&format!("{} · {}", self.status, self.detail), false),
            1 => self.sign_in(),
            2 => {
                if !self.cls.initialized {
                    self.notify("Language server is not connected", false);
                    return;
                }
                self.ask(
                    "winc/showPick",
                    json!({"title":"Sign out of GitHub Copilot",
                    "placeholder":"This may affect other editors sharing the same official GitHub login",
                    "items":[{"label":"Cancel"},{"label":"Confirm sign out of GitHub Copilot"}]}),
                    HostCall::Logout,
                );
            }
            3 => {
                self.stop();
                self.start(true);
            }
            4 => {
                let path = self
                    .cls
                    .process
                    .as_ref()
                    .map(|s| s.path.display().to_string())
                    .unwrap_or_default();
                self.notify(
                    &format!(
                        "Winc {} · CLS {} · {path}",
                        self.winc_version, self.cls.version
                    ),
                    false,
                );
            }
            5 => self.action("complete"),
            6 => self.action("next"),
            7 => self.notify(
                "Go to Winc Settings → Plugins → Copilot → Settings to change toggles and filters",
                false,
            ),
            _ => (),
        }
    }

    pub(super) fn action(&mut self, action: &str) {
        match action {
            "account" => self.account(),
            "complete" | "next" => {
                let inline = action == "complete";
                if (inline && !self.config.inline) || (!inline && !self.config.nes) {
                    self.notify(
                        "This feature is disabled; enable it in plugin settings",
                        false,
                    );
                    return;
                }
                self.invalidate();
                self.dirty = None;
                self.snapshot(
                    self.active,
                    Some(if inline {
                        Trigger::ManualInline
                    } else {
                        Trigger::ManualEdit
                    }),
                );
            }
            _ => (),
        }
    }

    pub(super) fn host_result(&mut self, kind: HostCall, result: &Value) {
        let index = result["index"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok());
        match kind {
            HostCall::Snapshot(id, manual) => self.got_snapshot(id, manual, result),
            HostCall::Verify(s) => self.verified(s, result),
            HostCall::Account => {
                if let Some(i) = index {
                    self.account_choice(i);
                }
            }
            HostCall::Login(cmd) => {
                if index == Some(0) {
                    self.finish_login(cmd);
                } else if !self.cls.authorized {
                    self.set_status("Signed out", "Sign-in cancelled; click here to retry");
                }
            }
            HostCall::Logout => {
                if index == Some(1) {
                    self.sign_out();
                }
            }
            HostCall::Message { id, actions } => {
                let choice = index
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|n| actions.get(n));
                self.message_choice(id, choice);
            }
        }
    }
}

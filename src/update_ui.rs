use super::{Palette, card, tr};
use crate::updater::{self, Downloaded, Event, Release};
use eframe::egui::{self, RichText};
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Check,
    Download,
    Launch,
}

#[derive(Default)]
enum UpdateState {
    #[default]
    Idle,
    Current,
    Available(Release),
    Ready(Downloaded),
    Running {
        job: Job,
        events: Receiver<Event>,
        progress: f32,
    },
    Error(&'static str),
}

#[derive(Default)]
pub(crate) struct UpdatePanel(UpdateState);

impl UpdatePanel {
    pub(crate) fn poll(&mut self) -> bool {
        self.0.poll()
    }

    pub(super) fn is_launching(&self) -> bool {
        matches!(
            self.0,
            UpdateState::Running {
                job: Job::Launch,
                ..
            }
        )
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        palette: Palette,
        language: &str,
        dirty: bool,
    ) {
        self.0.show(ui, palette, language, dirty);
    }
}

impl UpdateState {
    fn running(job: Job, events: Receiver<Event>) -> Self {
        Self::Running {
            job,
            events,
            progress: 0.0,
        }
    }

    fn poll(&mut self) -> bool {
        let Self::Running {
            events, progress, ..
        } = self
        else {
            return false;
        };
        loop {
            *self = match events.try_recv() {
                Ok(Event::Checked(Some(release))) => Self::Available(release),
                Ok(Event::Checked(None)) => Self::Current,
                Ok(Event::Progress { downloaded, total }) => {
                    *progress = (downloaded as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                    continue;
                }
                Ok(Event::Downloaded(download)) => Self::Ready(download),
                Ok(Event::InstallerStarted) => {
                    *self = Self::Idle;
                    return true;
                }
                Ok(Event::Failed(error)) => Self::Error(error.key()),
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Self::Error("update_error_worker"),
            };
            return false;
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, palette: Palette, language: &str, dirty: bool) {
        card(ui, palette, |ui| {
            ui.label(RichText::new(tr(language, "update_title")).strong());
            ui.label(
                RichText::new(format!(
                    "{} {}",
                    tr(language, "version"),
                    env!("CARGO_PKG_VERSION")
                ))
                .small()
                .color(palette.muted),
            );
            let status = match self {
                Self::Idle => tr(language, "update_idle"),
                Self::Current => tr(language, "update_current"),
                Self::Available(release) => {
                    tr(language, "update_available").replace("{version}", &release.version)
                }
                Self::Ready(download) => {
                    tr(language, "update_ready").replace("{version}", &download.version)
                }
                Self::Running { job, .. } => tr(
                    language,
                    match job {
                        Job::Check => "update_checking",
                        Job::Download => "update_downloading",
                        Job::Launch => "update_restarting",
                    },
                ),
                Self::Error(key) => tr(language, key),
            };
            let status_color = if matches!(self, Self::Error(_)) {
                ui.visuals().error_fg_color
            } else {
                palette.text
            };
            ui.label(RichText::new(status).color(status_color));
            if let Self::Running {
                job: Job::Download,
                progress,
                ..
            } = self
            {
                ui.add(
                    egui::ProgressBar::new(*progress)
                        .fill(palette.accent)
                        .show_percentage(),
                );
            }
            if dirty && matches!(self, Self::Ready(_)) {
                ui.label(
                    RichText::new(tr(language, "update_apply_first"))
                        .small()
                        .color(palette.muted),
                );
            }
            ui.horizontal_wrapped(|ui| {
                let busy = matches!(self, Self::Running { .. });
                let (label, enabled) = match self {
                    Self::Available(_) => ("update_download", true),
                    Self::Ready(_) => ("update_restart", !dirty),
                    _ => ("update_check", !busy),
                };
                if ui
                    .add_enabled(enabled, egui::Button::new(tr(language, label)))
                    .clicked()
                {
                    let ctx = ui.ctx().clone();
                    *self = match std::mem::take(self) {
                        Self::Available(release) => {
                            Self::running(Job::Download, updater::download(release, ctx))
                        }
                        Self::Ready(download) => Self::running(
                            Job::Launch,
                            updater::launch(download, language.into(), ctx),
                        ),
                        _ => Self::running(Job::Check, updater::check(ctx)),
                    };
                }
                ui.hyperlink_to(tr(language, "update_release_notes"), updater::RELEASES_URL);
            });
        });
    }
}

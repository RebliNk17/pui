//! Searchable things that are not conversations or files. Names only, never credentials.
use super::*;

#[derive(Clone)]
pub(super) enum Action {
    Setting(settings::SearchEntry),
    Menu(menu::Palette),
    Slash(String),
    Model { provider: String, id: String },
    Provider(String),
    Job(String),
    FactoryTask(String),
}
pub(super) struct Entry {
    pub kind: Kind,
    pub title: String,
    /// Shown at the right edge of the row.
    pub context: String,
    pub keywords: String,
    pub action: Action,
}

impl Pui {
    pub(super) fn search_catalog(&mut self) -> Vec<Entry> {
        let mut out: Vec<Entry> = settings::search_entries()
            .map(|entry| Entry {
                kind: Kind::Setting,
                title: entry.title.into(),
                context: entry.context(),
                keywords: entry.haystack(),
                action: Action::Setting(entry),
            })
            .collect();
        out.extend(
            self.palette_commands()
                .into_iter()
                .map(|(title, shortcut, command)| Entry {
                    kind: Kind::Command,
                    title,
                    context: shortcut.unwrap_or_else(|| "Command".into()),
                    keywords: "command".into(),
                    action: Action::Menu(command),
                }),
        );
        out.extend(
            self.slash_commands()
                .into_iter()
                .map(|(name, description)| Entry {
                    kind: Kind::Slash,
                    title: format!("/{name}"),
                    context: if name.starts_with("skill:") {
                        "Skill".into()
                    } else {
                        "Slash command".into()
                    },
                    keywords: format!("command skill {description}"),
                    action: Action::Slash(name),
                }),
        );
        let demo = self.demo;
        self.settings_view.providers.ensure_loaded(demo);
        out.extend(self.configured_models().into_iter().map(|model| {
            let provider = crate::accounts::display_provider(&model.provider);
            Entry {
                kind: Kind::Model,
                title: crate::model_names::display(&model.name, &model.id),
                keywords: format!("model {} {} {}", model.id, model.name, model.provider),
                context: provider,
                action: Action::Model {
                    provider: model.provider,
                    id: model.id,
                },
            }
        }));
        out.extend(
            self.settings_view
                .providers
                .search_rows()
                .into_iter()
                .map(|(id, title)| Entry {
                    kind: Kind::Provider,
                    title,
                    context: "Providers".into(),
                    keywords: format!("provider account {id}"),
                    action: Action::Provider(id),
                }),
        );
        out.extend(
            self.automation
                .job_summaries()
                .into_iter()
                .map(|(id, title)| Entry {
                    kind: Kind::Job,
                    title,
                    context: "Scheduled tasks".into(),
                    keywords: "scheduled task job monitor cron".into(),
                    action: Action::Job(id),
                }),
        );
        out.extend(self.factory.store.intents.iter().map(|intent| Entry {
            kind: Kind::Factory,
            title: intent.title.clone(),
            context: sessions::project_name(&intent.repo),
            keywords: format!(
                "software factory task {}",
                intent.objective.chars().take(400).collect::<String>()
            ),
            action: Action::FactoryTask(intent.id.clone()),
        }));
        out
    }

    pub(super) fn run_search_action(&mut self, action: Action) {
        let ctx = self.ctx.clone();
        self.remember_navigation();
        self.close_search();
        match action {
            Action::Setting(entry) => {
                self.settings_view.reveal(&ctx, &entry);
                self.settings_open = true;
            }
            Action::Model { provider, id } => {
                self.settings_view.reveal_model(&ctx, &provider, &id);
                self.settings_open = true;
            }
            Action::Provider(id) => {
                self.settings_view.reveal_provider(&ctx, &id);
                self.settings_open = true;
            }
            Action::Menu(command) => self.run_palette(command),
            Action::Slash(name) => {
                self.settings_open = false;
                self.kanban.open = false;
                self.factory.open = false;
                self.automation.open = false;
                self.tasks.open = false;
                self.insert_command(&ctx, &name);
            }
            Action::Job(id) => {
                self.settings_open = false;
                self.factory.open = false;
                self.open_automation();
                reveal::request(&ctx, &automation::reveal_key(&id), None);
            }
            Action::FactoryTask(id) => {
                self.open_factory();
                self.factory.show_task(&id);
            }
        }
        self.remember_navigation();
    }
}

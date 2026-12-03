//! Colors, icons and borders. Colour comes from [`TextStyle::from_env`]; glyph
//! capability comes from [`crate::output::use_unicode`] so widgets never branch on
//! the environment beyond reading it once.

use ratatui::style::{Color, Modifier, Style};

use belay_core::{Env, Style as TextStyle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub color: bool,
    pub unicode: bool,
}

impl Default for Theme {
    /// Plain and Unicode: what tests and `State::default()` use.
    fn default() -> Self {
        Theme {
            color: false,
            unicode: true,
        }
    }
}

impl Theme {
    #[cfg(test)]
    pub fn new(color: bool, unicode: bool) -> Self {
        Theme { color, unicode }
    }

    /// Build a theme from the environment alone: colour via
    /// [`TextStyle::from_env`], Unicode via [`crate::output::use_unicode`].
    pub fn from_env(env: &Env) -> Self {
        Theme {
            color: TextStyle::from_env(env).color,
            unicode: crate::output::use_unicode(env),
        }
    }

    fn fg(&self, color: Color) -> Style {
        if self.color {
            Style::new().fg(color)
        } else {
            Style::new()
        }
    }

    /// Icon and style for a ticket status. Blocked wins over everything; a
    /// ready ticket that is available (not blocked) is shown distinctly.
    pub fn status_style(
        &self,
        status: &str,
        blocked: bool,
        available: bool,
    ) -> (&'static str, Style) {
        let u = self.unicode;
        if blocked {
            return (if u { "\u{2298}" } else { "!" }, self.fg(Color::Red));
        }
        match status {
            "draft" => (if u { "\u{25cc}" } else { "-" }, self.fg(Color::DarkGray)),
            "ready" if available => (if u { "\u{25c9}" } else { "~" }, self.fg(Color::Cyan)),
            "ready" => (if u { "\u{25cb}" } else { "o" }, Style::new()),
            "active" => (if u { "\u{25d0}" } else { "*" }, self.fg(Color::Yellow)),
            "done" => (if u { "\u{25cf}" } else { "+" }, self.fg(Color::Green)),
            "abandoned" => (if u { "\u{2715}" } else { "x" }, self.fg(Color::Red)),
            _ => ("?", Style::new()),
        }
    }

    /// Active pane border yellow, inactive gray; bold marks active without color.
    pub fn border_style(&self, active: bool) -> Style {
        if self.color {
            Style::new().fg(if active { Color::Yellow } else { Color::Gray })
        } else if active {
            Style::new().add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        }
    }

    /// Selected row: inverse video, meaningful with or without color.
    pub fn selected_style(&self) -> Style {
        Style::new().add_modifier(Modifier::REVERSED)
    }

    pub fn key_style(&self) -> Style {
        self.fg(Color::Cyan)
    }

    /// Inline and fenced code in Markdown bodies: yellow, or dim without color.
    pub fn code_style(&self) -> Style {
        if self.color {
            Style::new().fg(Color::Yellow)
        } else {
            Style::new().add_modifier(Modifier::DIM)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Status;

    fn env(vars: &[(&str, &str)], tty: bool) -> Env {
        Env {
            vars: vars
                .iter()
                .map(|(k, v)| (k.to_string(), (*v).into()))
                .collect(),
            stdin_tty: tty,
            stdout_tty: tty,
            ..Env::default()
        }
    }

    /// Every status with neither flag set, plus the two `ready` rows that carry
    /// the blocked and available styles. The first five come from
    /// [`Status::ALL`], so a status added to the domain cannot slip past the
    /// icon test.
    fn statuses() -> Vec<(&'static str, bool, bool)> {
        let mut v: Vec<_> = Status::ALL
            .iter()
            .map(|s| (s.as_str(), false, false))
            .collect();
        v.extend([("ready", true, false), ("ready", false, true)]);
        v
    }

    #[test]
    fn icons_are_distinct_in_both_modes() {
        for unicode in [true, false] {
            let t = Theme::new(true, unicode);
            let all = statuses();
            let mut icons: Vec<_> = all
                .iter()
                .map(|(s, b, a)| t.status_style(s, *b, *a).0)
                .collect();
            icons.sort();
            icons.dedup();
            assert_eq!(icons.len(), all.len(), "unicode={unicode}");
        }
    }

    #[test]
    fn colors_match_the_map() {
        let t = Theme::new(true, true);
        let fg = |s, b, a| t.status_style(s, b, a).1.fg;
        assert_eq!(fg("draft", false, false), Some(Color::DarkGray));
        assert_eq!(fg("ready", false, false), None);
        assert_eq!(fg("ready", false, true), Some(Color::Cyan));
        assert_eq!(fg("active", false, false), Some(Color::Yellow));
        assert_eq!(fg("done", false, false), Some(Color::Green));
        assert_eq!(fg("abandoned", false, false), Some(Color::Red));
        assert_eq!(fg("ready", true, false), Some(Color::Red));
    }

    #[test]
    fn no_color_yields_no_colors() {
        let t = Theme::new(false, true);
        for (s, b, a) in statuses() {
            let st = t.status_style(s, b, a).1;
            assert_eq!((st.fg, st.bg), (None, None));
        }
        for active in [true, false] {
            let st = t.border_style(active);
            assert_eq!((st.fg, st.bg), (None, None));
        }
        assert_eq!(t.key_style().fg, None);
        assert!(t.selected_style().add_modifier.contains(Modifier::REVERSED));
    }

    #[test]
    fn theme_colour_follows_env() {
        // stdout_tty=true, NO_COLOR unset → colour
        let tty = Env {
            vars: Default::default(),
            stdin_tty: true,
            stdout_tty: true,
            ..Env::default()
        };
        assert!(Theme::from_env(&tty).color);
        // stdout_tty=false → no colour
        let pipe = Env {
            vars: Default::default(),
            stdin_tty: false,
            stdout_tty: false,
            ..Env::default()
        };
        assert!(!Theme::from_env(&pipe).color);
        // stdout_tty=true, NO_COLOR="1" → no colour
        let nc = Env {
            vars: [("NO_COLOR".into(), "1".into())].into_iter().collect(),
            stdin_tty: true,
            stdout_tty: true,
            ..Env::default()
        };
        assert!(!Theme::from_env(&nc).color);
        // stdout_tty=true, NO_COLOR="" (empty) → colour (empty means unset)
        let empty = Env {
            vars: [("NO_COLOR".into(), "".into())].into_iter().collect(),
            stdin_tty: true,
            stdout_tty: true,
            ..Env::default()
        };
        assert!(Theme::from_env(&empty).color);
    }

    #[test]
    fn theme_and_graph_agree_on_glyphs() {
        use crate::graph;
        use crate::model::{Blocker, ListResult, Ticket};

        fn ticket(id: &str, blocked_by: &[(&str, &str)]) -> Ticket {
            Ticket {
                archived_at: None,
                available: false,
                blocked: !blocked_by.is_empty(),
                blocking_decisions: vec![],
                blocked_by: blocked_by
                    .iter()
                    .map(|(b, s)| Blocker {
                        id: b.to_string(),
                        status: s.to_string(),
                        title: String::new(),
                        worktree: None,
                    })
                    .collect(),
                claim_touched_at: None,
                claimed_by: None,
                created_at: String::new(),
                criteria: Default::default(),
                done_at: None,
                for_who: "agent".into(),
                id: id.into(),
                parent: None,
                project: Default::default(),
                status: "ready".into(),
                subtasks: vec![],
                title: id.into(),
                updated_at: String::new(),
                worktree: None,
            }
        }

        // A two-ticket graph where B is blocked by A, so render_text draws a branch.
        let list = ListResult {
            tickets: vec![ticket("B", &[("A", "ready")]), ticket("A", &[])],
        };
        let g = graph::build(&list).unwrap();

        for vars in &[
            vec![("LANG", "en_US.UTF-8")],
            vec![("LANG", "C")],
            vec![("TERM", "linux"), ("LANG", "en_US.UTF-8")],
            vec![],
        ] {
            let e = env(vars, true);
            let theme_unicode = Theme::from_env(&e).unicode;
            assert_eq!(
                theme_unicode,
                crate::output::use_unicode(&e),
                "theme and output disagree for {vars:?}"
            );
            let rendered = graph::render_text(&g, theme_unicode, false);
            if theme_unicode {
                assert!(
                    rendered.contains("\u{2514}\u{2500}"),
                    "expected \u{2514}\u{2500} for {vars:?}: {rendered}"
                );
                assert!(!rendered.contains("`--"), "unexpected ASCII for {vars:?}");
            } else {
                assert!(
                    rendered.contains("`--"),
                    "expected `-- for {vars:?}: {rendered}"
                );
                assert!(
                    !rendered.contains("\u{2514}\u{2500}"),
                    "unexpected Unicode for {vars:?}"
                );
            }
        }
    }
}

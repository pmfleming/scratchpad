use serde::{Deserialize, Serialize};

/// Where the tab list shows its New Tab button: before the tabs, after
/// them, or not at all. Start and end follow the list: left and right of a
/// top or bottom list, top and bottom of a left or right one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NewTabButton {
    Start,
    #[default]
    End,
    Hidden,
}

impl NewTabButton {
    pub(crate) const ALL: [Self; 3] = [Self::Start, Self::End, Self::Hidden];

    /// The choice's name beside a tab list that runs down (`vertical`) or across.
    pub(crate) fn caption(self, vertical: bool) -> &'static str {
        match (self, vertical) {
            (Self::Start, false) => "Left",
            (Self::End, false) => "Right",
            (Self::Start, true) => "Top",
            (Self::End, true) => "Bottom",
            (Self::Hidden, _) => "Hidden",
        }
    }

    /// The button's length and its gap along the tab list, both taken from the
    /// tabs' space (subtracted one after the other, as before the setting).
    pub(crate) fn footprint(self, button: f32, gap: f32) -> (f32, f32) {
        if self == Self::Hidden {
            (0.0, 0.0)
        } else {
            (button, gap)
        }
    }
}

impl super::AppSettings {
    #[must_use]
    pub(crate) fn new_tab_button(&self) -> NewTabButton {
        self.workspace.new_tab_button
    }
}

#[cfg(test)]
mod tests {
    use super::NewTabButton;
    use crate::app::services::settings_store::parse_toml_settings;

    #[test]
    fn settings_files_name_each_place_and_old_files_keep_the_button_at_the_end() {
        for (case, toml, expected) in [
            ("missing section", "", Some(NewTabButton::End)),
            ("missing key", "[workspace]\n", Some(NewTabButton::End)),
            (
                "start",
                "[workspace]\nnew_tab_button = \"start\"\n",
                Some(NewTabButton::Start),
            ),
            (
                "end",
                "[workspace]\nnew_tab_button = \"end\"\n",
                Some(NewTabButton::End),
            ),
            (
                "hidden",
                "[workspace]\nnew_tab_button = \"hidden\"\n",
                Some(NewTabButton::Hidden),
            ),
            // Like every other enum setting: the file is rejected as a whole.
            ("unknown", "[workspace]\nnew_tab_button = \"left\"\n", None),
        ] {
            let parsed = parse_toml_settings(toml).ok();
            assert_eq!(
                parsed.as_ref().map(|settings| settings.new_tab_button()),
                expected,
                "{case}"
            );
            if let Some(settings) = parsed {
                let written = toml::to_string(&settings).unwrap();
                let again = parse_toml_settings(&written).unwrap();
                assert_eq!(again.new_tab_button(), settings.new_tab_button(), "{case}");
            }
        }
    }

    #[test]
    fn captions_follow_the_tab_list_and_hidden_takes_no_space() {
        for (button, across, down, footprint) in [
            (NewTabButton::Start, "Left", "Top", (30.0, 4.0)),
            (NewTabButton::End, "Right", "Bottom", (30.0, 4.0)),
            (NewTabButton::Hidden, "Hidden", "Hidden", (0.0, 0.0)),
        ] {
            assert_eq!(button.caption(false), across, "{button:?}");
            assert_eq!(button.caption(true), down, "{button:?}");
            assert_eq!(button.footprint(30.0, 4.0), footprint, "{button:?}");
        }
    }
}

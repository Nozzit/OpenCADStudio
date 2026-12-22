//! A plugin's tab strip (API v57) in a palette-style dock panel.

use iced::widget::column;

use super::*;

impl PluginPanelState {
    /// The tab strip `id`: the kit's tabs over the full width, and the
    /// selected tab's page under them. Picking a tab sends a choice
    /// selection, so the plugin hears it like a radio group.
    pub(super) fn palette_tabs<'a>(
        &'a self,
        id: &'a str,
        labels: &'a [String],
        pages: &'a [DialogControl],
        default_index: usize,
        is_disabled: bool,
    ) -> Element<'a, Message> {
        let selected = self.choice_values.get(id).copied().unwrap_or(default_index);
        let tabs = labels
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let pick = Message::PluginPanel(PluginPanelMsg::ChoiceSelect(
                    self.def.id.clone(),
                    id.to_string(),
                    index,
                    label.clone(),
                ));
                (label.clone(), (!is_disabled).then_some(pick))
            })
            .collect();
        column![kit::tab_strip(tabs, selected)]
            .extend(
                pages
                    .get(selected)
                    .map(|page| self.view_field_item(page, is_disabled)),
            )
            .spacing(km::TOOL_GAP)
            .width(Fill)
            .into()
    }
}

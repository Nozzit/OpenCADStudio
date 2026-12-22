//! A plugin's tab strip (API v57) in a palette-style dock panel.

use iced::widget::{button, column, container, row, text};
use iced::{Element, Fill, Length};

use super::*;
use crate::ui::style::text_metrics;
use crate::ui::window::plugin_dialog::tab_style;

impl PluginPanelState {
    /// The tab strip `id`: one button per label over the full width, the
    /// selected one in the primary colour, and the selected tab's page under
    /// them. Picking a tab sends a choice selection, so the plugin hears it
    /// like a radio group.
    pub(super) fn palette_tabs<'a>(
        &'a self,
        id: &'a str,
        labels: &'a [String],
        pages: &'a [DialogControl],
        default_index: usize,
        is_disabled: bool,
    ) -> Element<'a, Message> {
        let selected = self.choice_values.get(id).copied().unwrap_or(default_index);
        let mut strip = row![].spacing(2);
        for (index, label) in labels.iter().enumerate() {
            let caption = text(label.as_str())
                .size(ui_text::UI)
                .line_height(ui_text::line())
                .wrapping(iced::widget::text::Wrapping::None);
            let mut tab = button(container(caption).center(Fill).clip(true))
                .padding([0.0, km::CELL_PAD_X])
                .width(tab_share(label))
                .height(km::TOOL_H)
                .style(tab_style(index == selected));
            if !is_disabled {
                tab = tab.on_press(Message::PluginPanel(PluginPanelMsg::ChoiceSelect(
                    self.def.id.clone(),
                    id.to_string(),
                    index,
                    label.clone(),
                )));
            }
            strip = strip.push(tab);
        }
        column![strip]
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

/// The part of the strip's width a tab gets: in proportion to its label, so
/// a long one is not cut while a short one has room to spare.
fn tab_share(label: &str) -> Length {
    let natural = text_metrics::width(label, ui_text::UI, false) + 2.0 * km::MENU_PAD_X;
    Length::FillPortion(natural.ceil() as u16)
}

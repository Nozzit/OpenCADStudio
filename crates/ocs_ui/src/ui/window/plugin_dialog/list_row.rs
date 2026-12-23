//! A plugin's flat list row (API v88), in a dialog and in both dock panel
//! styles.

use iced::widget::{button, column, container, mouse_area, text};
use iced::{Element, Length, Theme};
use ocs_plugin_api::dialog::RowMark;

use super::*;
use crate::ui::{icons, kit};
use crate::ui::style::{chrome, kit_metrics as km, text as ui_text};

/// The deepest indent a list row is drawn with: a deeper one would leave its
/// title no room in a narrow panel.
const MAX_INDENT: u8 = 6;

/// The parts of a list row that report a press.
enum Part {
    Row,
    Mark(bool),
    Button,
}

/// The message a press on `part` of the row `id` sends, from a dialog
/// (`panel` `None`) or a dock panel.
fn press(panel: Option<&str>, id: &str, part: Part) -> Message {
    let id = id.to_string();
    match (panel.map(str::to_string), part) {
        (Some(panel), Part::Row) => {
            Message::PluginPanel(PluginPanelMsg::ButtonClick(panel, id, None))
        }
        (Some(panel), Part::Mark(on)) => {
            Message::PluginPanel(PluginPanelMsg::BoolToggle(panel, id, on))
        }
        (Some(panel), Part::Button) => Message::PluginPanel(PluginPanelMsg::RowButton(panel, id)),
        (None, Part::Row) => Message::PluginDialog(PluginDialogMsg::ButtonClick(id, None)),
        (None, Part::Mark(on)) => Message::PluginDialog(PluginDialogMsg::BoolToggle(id, on)),
        (None, Part::Button) => Message::PluginDialog(PluginDialogMsg::ControlEvent(
            id,
            "button".to_string(),
            None,
        )),
    }
}

/// The [`DialogControl::ListRow`] `control` with its mark `on`. A cut title
/// or note shows whole in a tooltip, unless the plugin gave the row a
/// tooltip of its own (`has_tip`).
pub(crate) fn list_row<'a>(
    panel: Option<&str>,
    control: &'a DialogControl,
    on: bool,
    has_tip: bool,
    is_disabled: bool,
) -> Element<'a, Message> {
    let DialogControl::ListRow {
        id,
        title,
        detail,
        detail_style,
        mark,
        fold,
        note,
        button,
        indent,
    } = control
    else {
        return column![].into();
    };
    let message = |part| (!is_disabled).then(|| press(panel, id, part));
    let mut row = kit::tree_row(title)
        .depth(u16::from((*indent).min(MAX_INDENT)))
        .line_h(km::TOOL_H)
        .muted(is_disabled)
        .tip_when_cut(!has_tip);
    if let Some(open) = fold {
        row = row.caret(*open);
    }
    if let Some(mark) = mark {
        row = row.icon(mark_cell(*mark, on, message(Part::Mark(!on))));
    }
    if let Some(note) = note {
        row = row.note(note);
    }
    if let Some(detail) = detail {
        row = row.detail(in_text_style(
            text(detail).size(ui_text::UI).line_height(ui_text::line()),
            *detail_style,
        ));
    }
    if let Some(caption) = button {
        let button = kit::row_button(caption, message(Part::Button));
        row = row.trailing(match panel {
            Some(_) => button,
            None => button.style(dialog_row_button_style),
        });
    }
    if let Some(click) = message(Part::Row) {
        row = row.on_press(click);
    }
    row.view()
}

/// A row's button in a dialog, in the colours of the dialog's own buttons:
/// the palettes' button is nearly white, as a light dialog is.
fn dialog_row_button_style(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = button_style(false)(theme, status);
    if status == button::Status::Disabled {
        style.text_color = chrome::muted(theme);
    }
    style
}

/// The mark of a row, `on` or not, in the kit's square cell of a toggle: a
/// press beside the small check box still toggles it.
fn mark_cell<'a>(mark: RowMark, on: bool, toggle: Option<Message>) -> Element<'a, Message> {
    let eye = if on { icons::EYE } else { icons::EYE_OFF };
    match (mark, &toggle) {
        (RowMark::Eye(_), Some(_)) => {
            kit::toggle_cell(icons::semantic(eye, km::ROW_ICON), toggle)
        }
        (RowMark::Eye(_), None) => {
            kit::toggle_cell(icons::semantic_disabled(eye, km::ROW_ICON), None)
        }
        (RowMark::Check(_), _) => {
            let check = container(kit::form::check_box(on, toggle.clone()))
                .center(Length::Fixed(km::ROW_H));
            match toggle {
                Some(toggle) => mouse_area(check)
                    .on_press(toggle)
                    .interaction(iced::mouse::Interaction::Pointer)
                    .into(),
                None => check.into(),
            }
        }
    }
}

/// The controls that show, one under another and `gap` apart; list rows
/// that follow one another touch, as in the host's lists.
pub(crate) fn stacked<'a>(
    controls: &'a [DialogControl],
    hidden: &HashSet<String>,
    gap: f32,
    view: impl Fn(&'a DialogControl) -> Element<'a, Message>,
) -> iced::widget::Column<'a, Message> {
    let shown: Vec<_> = controls
        .iter()
        .filter(|control| !control.id().is_some_and(|id| hidden.contains(id)))
        .collect();
    let is_row = |control: &DialogControl| matches!(control, DialogControl::ListRow { .. });
    shown
        .chunk_by(|above, below| is_row(above) && is_row(below))
        .fold(column![].spacing(gap), |stack, group| match group {
            [control] => stack.push(view(control)),
            rows => stack.push(column(rows.iter().map(|row| view(row)))),
        })
}

//! A table of editable settings: column labels once in a header row, one
//! line per entry, and footer rows for an add action or a note. When its
//! columns do not fit the width it is given, each entry stacks its fields
//! under their labels.

use super::{
    Button, SettingsNoteTone, control_height_md, settings_detail_container, settings_note,
    settings_row_separator_color,
};
use crate::icons::svg_icon;
use crate::text_input::TEXT_INPUT_FIELD_TEXT_INSET_PX;
use crate::theme::AppTheme;
use crate::tooltip::GitCometTooltipExt as _;
use crate::ui_scale::UiScale;
use gpui::prelude::*;
use gpui::{AnyElement, Div, Pixels, SharedString, Stateful, div, px};

const COLUMN_GAP_PX: f32 = 8.0;
const ROW_INSET_PX: f32 = 8.0;
const HEADER_HEIGHT_PX: f32 = 28.0;
const HELP_ICON_SIZE_PX: f32 = 12.0;
const MARK_ICON_SIZE_PX: f32 = 12.0;
const STACKED_FIELDS_PER_LINE: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
enum ColumnWidth {
    /// Shares the width left over equally, never narrower than this.
    Flex {
        min_px: f32,
    },
    Fixed {
        px: f32,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ColumnKind {
    /// Holds a text field; its label lines up with the field's text.
    Field,
    /// Holds a control with its own padding, such as a checkbox.
    Control,
    /// A mark between two fields, left out when the entry stacks.
    Separator,
    /// The entry's trailing action, at its top right when it stacks.
    Action,
}

#[derive(Clone, Debug)]
pub struct SettingsTableColumn {
    label: SharedString,
    help: Option<SharedString>,
    width: ColumnWidth,
    kind: ColumnKind,
}

impl SettingsTableColumn {
    fn new(label: impl Into<SharedString>, width: ColumnWidth, kind: ColumnKind) -> Self {
        Self {
            label: label.into(),
            help: None,
            width,
            kind,
        }
    }

    /// A text field that shares the leftover width.
    pub fn field(label: impl Into<SharedString>, min_px: f32) -> Self {
        Self::new(label, ColumnWidth::Flex { min_px }, ColumnKind::Field)
    }

    /// A field of one width, such as a short list of choices.
    pub fn fixed_field(label: impl Into<SharedString>, px: f32) -> Self {
        Self::new(label, ColumnWidth::Fixed { px }, ColumnKind::Field)
    }

    /// A checkbox or similar control.
    pub fn control(label: impl Into<SharedString>, px: f32) -> Self {
        Self::new(label, ColumnWidth::Fixed { px }, ColumnKind::Control)
    }

    pub fn separator(px: f32) -> Self {
        Self::new("", ColumnWidth::Fixed { px }, ColumnKind::Separator)
    }

    pub fn action(px: f32) -> Self {
        Self::new("", ColumnWidth::Fixed { px }, ColumnKind::Action)
    }

    /// Explains the column in a tooltip on its header.
    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }

    fn min_px(&self) -> f32 {
        match self.width {
            ColumnWidth::Flex { min_px } => min_px,
            ColumnWidth::Fixed { px } => px,
        }
    }

    fn sized(&self, cell: Div, scale: UiScale) -> Div {
        match self.width {
            ColumnWidth::Flex { min_px } => cell.flex_1().min_w(scale.px(min_px)),
            ColumnWidth::Fixed { px } => cell.flex_none().w(scale.px(px)),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SettingsTableLayout {
    Columns,
    Stacked,
}

pub struct SettingsTable {
    id: SharedString,
    columns: Vec<SettingsTableColumn>,
    layout: SettingsTableLayout,
    scale: UiScale,
    rows: Vec<(SharedString, Vec<AnyElement>)>,
    footers: Vec<AnyElement>,
    note: Option<SharedString>,
}

impl SettingsTable {
    /// A table for a container `available` wide: its columns sit side by
    /// side when every one fits at its narrowest, and stack otherwise.
    pub fn new(
        id: impl Into<SharedString>,
        columns: Vec<SettingsTableColumn>,
        available: Pixels,
        scale: UiScale,
    ) -> Self {
        Self {
            id: id.into(),
            layout: fit(&columns, available, scale),
            scale,
            columns,
            rows: Vec::new(),
            footers: Vec::new(),
            note: None,
        }
    }

    /// How the entries are laid out, for a cell that differs between the two.
    pub fn layout(&self) -> SettingsTableLayout {
        self.layout
    }

    /// One entry, a cell per column. `id` is the row's debug selector and the
    /// name of its hover group, for cells that show more while it is hovered.
    pub fn row(mut self, id: impl Into<SharedString>, cells: Vec<AnyElement>) -> Self {
        assert_eq!(cells.len(), self.columns.len(), "a cell per column");
        self.rows.push((id.into(), cells));
        self
    }

    /// A full-width row under the entries, such as the action that adds one.
    pub fn footer(mut self, content: impl IntoElement) -> Self {
        self.footers.push(content.into_any_element());
        self
    }

    /// A line of explanation closing the table, lined up with the text of
    /// its fields. Its debug selector is `{id}_note`.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn render(self, theme: AppTheme) -> Stateful<Div> {
        let (layout, scale) = (self.layout, self.scale);
        let separator = settings_row_separator_color(theme);
        let mut table = settings_detail_container(self.id.clone(), theme);
        if layout == SettingsTableLayout::Columns {
            table = table.child(header(&self.id, &self.columns, theme, scale));
        }
        for (index, (id, cells)) in self.rows.into_iter().enumerate() {
            let row = match layout {
                SettingsTableLayout::Columns => columns_row(id, &self.columns, cells, scale),
                SettingsTableLayout::Stacked => stacked_row(id, &self.columns, cells, theme, scale),
            };
            let ruled = index > 0 || layout == SettingsTableLayout::Columns;
            table = table.child(row.when(ruled, |row| row.border_t_1().border_color(separator)));
        }
        let note = self.note.map(|note| {
            let selector = format!("{}_note", self.id);
            settings_note(note, SettingsNoteTone::Secondary, theme)
                .debug_selector(move || selector.clone())
                .px(scale.px(ROW_INSET_PX + TEXT_INPUT_FIELD_TEXT_INSET_PX))
                .py_2()
                .border_t_1()
                .border_color(separator)
        });
        let entries = table;
        let table = self.footers.into_iter().fold(entries, |table, footer| {
            table.child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .p_1()
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(separator)
                    .child(footer),
            )
        });
        table.children(note)
    }
}

fn fit(columns: &[SettingsTableColumn], available: Pixels, scale: UiScale) -> SettingsTableLayout {
    let gaps = COLUMN_GAP_PX * columns.len().saturating_sub(1) as f32;
    let needed =
        columns.iter().map(SettingsTableColumn::min_px).sum::<f32>() + gaps + ROW_INSET_PX * 2.0;
    if available >= scale.px(needed) {
        SettingsTableLayout::Columns
    } else {
        SettingsTableLayout::Stacked
    }
}

/// The mark a separator column holds, such as the arrow between a source and
/// its target.
pub fn settings_table_mark(icon: &'static str, theme: AppTheme, scale: UiScale) -> gpui::Svg {
    svg_icon(
        icon,
        theme.colors.foreground.secondary,
        scale.px(MARK_ICON_SIZE_PX),
    )
}

/// Text in a field column that is not editable, lined up with the text of the
/// fields around it.
pub fn settings_table_text(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    theme: AppTheme,
    scale: UiScale,
) -> Stateful<Div> {
    let id = id.into();
    let debug = id.to_string();
    let text = text.into();
    div()
        .id(id)
        .debug_selector(move || debug.clone())
        .w_full()
        .min_w(px(0.0))
        .px(scale.px(TEXT_INPUT_FIELD_TEXT_INSET_PX))
        .text_size(theme.ui_text(13.0))
        .truncate()
        .child(text.clone())
        .gitcomet_tooltip(theme, text)
}

/// The footer action that adds an entry; the caller attaches the click.
pub fn settings_table_add_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    theme: AppTheme,
    scale: UiScale,
) -> Button {
    Button::new(id, label)
        .start_slot(svg_icon(
            "icons/plus.svg",
            theme.colors.foreground.secondary,
            scale.px(MARK_ICON_SIZE_PX),
        ))
        .borderless()
}

fn line(scale: UiScale) -> Div {
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .gap(scale.px(COLUMN_GAP_PX))
        .px(scale.px(ROW_INSET_PX))
}

fn label(text: SharedString, theme: AppTheme) -> Div {
    div()
        .min_w(px(0.0))
        .text_size(theme.ui_text(12.0))
        .text_color(theme.colors.foreground.secondary)
        .truncate()
        .child(text)
}

fn label_inset(kind: ColumnKind, cell: Div, scale: UiScale) -> Div {
    match kind {
        ColumnKind::Field => cell.pl(scale.px(TEXT_INPUT_FIELD_TEXT_INSET_PX)),
        ColumnKind::Control => cell.pl_1(),
        ColumnKind::Separator | ColumnKind::Action => cell,
    }
}

fn header(
    table: &SharedString,
    columns: &[SettingsTableColumn],
    theme: AppTheme,
    scale: UiScale,
) -> Div {
    let cells = columns.iter().enumerate().map(|(index, column)| {
        let selector = format!("{table}_header_{index}");
        let cell = label_inset(
            column.kind,
            column.sized(div().flex().items_center().gap_1(), scale),
            scale,
        )
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .child(label(column.label.clone(), theme));
        match column.help.clone() {
            Some(help) => cell
                .child(svg_icon(
                    "icons/question.svg",
                    theme.colors.foreground.secondary,
                    scale.px(HELP_ICON_SIZE_PX),
                ))
                .gitcomet_tooltip(theme, help),
            None => cell,
        }
    });
    line(scale).h(scale.px(HEADER_HEIGHT_PX)).children(cells)
}

fn columns_row(
    id: SharedString,
    columns: &[SettingsTableColumn],
    cells: Vec<AnyElement>,
    scale: UiScale,
) -> Stateful<Div> {
    let debug = id.to_string();
    let cells = columns.iter().zip(cells).map(|(column, cell)| {
        let slot = column.sized(div().min_w(px(0.0)).flex().items_center(), scale);
        let slot = match column.kind {
            ColumnKind::Separator | ColumnKind::Action => slot.justify_center(),
            ColumnKind::Field | ColumnKind::Control => slot,
        };
        slot.child(cell)
    });
    line(scale)
        .id(id.clone())
        .group(id)
        .debug_selector(move || debug.clone())
        .min_h(control_height_md(scale))
        .py_1()
        .children(cells)
}

fn stacked_row(
    id: SharedString,
    columns: &[SettingsTableColumn],
    cells: Vec<AnyElement>,
    theme: AppTheme,
    scale: UiScale,
) -> Stateful<Div> {
    let debug = id.to_string();
    let mut fields = Vec::new();
    let mut action = None;
    for (index, (column, cell)) in columns.iter().zip(cells).enumerate() {
        match column.kind {
            ColumnKind::Field | ColumnKind::Control => fields.push(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        label_inset(column.kind, div().min_w(px(0.0)), scale).child({
                            let selector = format!("{id}_label_{index}");
                            label(column.label.clone(), theme)
                                .debug_selector(move || selector.clone())
                        }),
                    )
                    .child(cell),
            ),
            ColumnKind::Action => action = Some(cell),
            ColumnKind::Separator => {}
        }
    }
    let mut row = div()
        .id(id.clone())
        .group(id)
        .debug_selector(move || debug.clone())
        .relative()
        .w_full()
        .min_w(px(0.0))
        .p(scale.px(ROW_INSET_PX))
        .flex()
        .flex_col()
        .gap_2();
    let mut fields = fields.into_iter().peekable();
    while fields.peek().is_some() {
        let mut pair = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .gap(scale.px(COLUMN_GAP_PX));
        for _ in 0..STACKED_FIELDS_PER_LINE {
            pair = pair.child(fields.next().unwrap_or_else(|| div().flex_1()));
        }
        row = row.child(pair);
    }
    row.children(action.map(|action| div().absolute().top_1().right_1().child(action)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::redraw;

    struct Tables {
        theme: AppTheme,
    }

    fn columns() -> Vec<SettingsTableColumn> {
        vec![
            SettingsTableColumn::field("Name", 100.0),
            SettingsTableColumn::separator(16.0),
            SettingsTableColumn::field("Target", 100.0),
            SettingsTableColumn::control("Tag", 80.0).help("Tags the result."),
            SettingsTableColumn::action(24.0),
        ]
    }

    fn table(id: &'static str, available: f32, theme: AppTheme) -> Div {
        let scale = UiScale::from_percent(100);
        let cell = |name: &'static str| {
            div()
                .debug_selector(move || format!("{id}_{name}"))
                .w_full()
                .h(px(20.0))
                .into_any_element()
        };
        div().w(px(available)).child(
            SettingsTable::new(id, columns(), px(available), scale)
                .row(
                    format!("{id}_row"),
                    vec![
                        cell("name"),
                        cell("arrow"),
                        cell("target"),
                        cell("tag"),
                        cell("remove"),
                    ],
                )
                .footer(
                    div()
                        .debug_selector(move || format!("{id}_add"))
                        .child("Add"),
                )
                .note("What the entry does.")
                .render(theme),
        )
    }

    impl gpui::Render for Tables {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(table("wide", 600.0, self.theme))
                .child(table("narrow", 300.0, self.theme))
        }
    }

    fn tables(cx: &mut gpui::TestAppContext) -> &mut gpui::VisualTestContext {
        let theme = AppTheme::gitcomet_dark();
        let (_view, cx) = cx.add_window_view(|_, _| Tables { theme });
        redraw(cx);
        cx
    }

    #[test]
    fn a_table_stacks_only_when_its_columns_cannot_fit() {
        let scale = UiScale::from_percent(100);
        let needed = 100.0 + 16.0 + 100.0 + 80.0 + 24.0 + 4.0 * COLUMN_GAP_PX + 2.0 * ROW_INSET_PX;
        let layout = |width| fit(&columns(), px(width), scale);
        assert_eq!(layout(needed), SettingsTableLayout::Columns);
        assert_eq!(layout(needed - 1.0), SettingsTableLayout::Stacked);
    }

    #[gpui::test]
    fn header_labels_share_their_columns_with_the_cells_below(cx: &mut gpui::TestAppContext) {
        let cx = tables(cx);
        let bounds =
            |cx: &mut gpui::VisualTestContext, selector| cx.debug_bounds(selector).unwrap();
        for (header, cell) in [
            ("wide_header_0", "wide_name"),
            ("wide_header_2", "wide_target"),
            ("wide_header_3", "wide_tag"),
        ] {
            let (header, cell) = (bounds(cx, header), bounds(cx, cell));
            assert_eq!(header.left(), cell.left());
            assert_eq!(header.size.width, cell.size.width);
        }
        let (name, target) = (bounds(cx, "wide_name"), bounds(cx, "wide_target"));
        assert_eq!(name.size.width, target.size.width);
        assert_eq!(name.top(), target.top(), "one line per entry");
        let add = bounds(cx, "wide_add");
        assert!(add.top() > name.bottom());
        assert!(
            bounds(cx, "wide_note").top() >= add.bottom(),
            "the note closes the table"
        );
    }

    #[gpui::test]
    fn a_stacked_entry_drops_the_header_and_separator_and_keeps_every_field(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = tables(cx);
        assert!(cx.debug_bounds("wide_header_0").is_some());
        assert!(cx.debug_bounds("narrow_header_0").is_none());
        assert!(cx.debug_bounds("wide_arrow").is_some());
        assert!(cx.debug_bounds("narrow_arrow").is_none());

        let row = cx.debug_bounds("narrow_row").unwrap();
        let name = cx.debug_bounds("narrow_name").unwrap();
        let tag = cx.debug_bounds("narrow_tag").unwrap();
        let remove = cx.debug_bounds("narrow_remove").unwrap();
        assert!(tag.top() > name.bottom(), "fields wrap onto further lines");
        assert!(
            name.top() > row.top() + px(ROW_INSET_PX),
            "a label sits above the field"
        );
        let label = cx.debug_bounds("narrow_row_label_0").unwrap();
        assert_eq!(
            label.left() - name.left(),
            px(TEXT_INPUT_FIELD_TEXT_INSET_PX),
            "a field's label starts where its text does"
        );
        for cell in [name, tag, remove] {
            assert!(cell.left() >= row.left() && cell.right() <= row.right());
        }
        assert!(
            remove.top() < name.top(),
            "the action sits at the top right"
        );
    }
}

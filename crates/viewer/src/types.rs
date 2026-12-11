//! Room types (docs/DESIGN.md §5.2b, ADR-0006): the left dock's third tab.
//! A list of the drawing's room types, each with its colour and how many
//! measured rooms have it, and under it the selected type's editor: its
//! name and its finishes, each an item measured on the room one way.
//!
//! Above the list, the office's item list the finishes count towards
//! (§5.2f): its file, or the command to import one. With a list, a finish's
//! item field offers its items as the engineer types, shows the picked
//! item's unit, and says under the field what doesn't fit.
//!
//! The setup lives in [`Rooms`]; this view only shows and edits it. Typing
//! into a field is one undo step; Ctrl+Z puts back what was there.

use etk_rooms::boq::{Binding, Measure, RoomType, finish_lines};
use etk_rooms::items::{BillRow, unit_kind};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IndexPath, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    list::{List, ListDelegate, ListItem, ListState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, Rgba,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, rems,
};

use crate::actions::{ImportItemList, RemoveItemList};
use crate::format::{ltr, plural};
use crate::item_picker::ItemPicks;
use crate::rooms::{MeasureKind, Rooms, parse_height};

/// The swatch colour of the type at `index`, from the canvas theme, so the
/// list matches the plan's fills.
pub(crate) fn swatch(index: usize, cx: &App) -> Rgba {
    let [r, g, b] = crate::canvas::canvas_style(cx).room_type(index);
    Rgba { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }
}

/// Rows the type list shows before it scrolls.
const LIST_ROWS: usize = 8;

/// The list of room types.
pub(crate) struct TypeList {
    rooms: Entity<Rooms>,
}

impl ListDelegate for TypeList {
    type Item = ListItem;

    fn items_count(&self, _: usize, cx: &App) -> usize {
        self.rooms.read(cx).setup().types.len()
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let rooms = self.rooms.read(cx);
        let t = rooms.setup().types.get(ix.row)?;
        let n = rooms.rooms_of_type(&t.name);
        let selected = rooms.selected_type() == Some(ix.row);
        let theme = cx.theme();
        let count = if n == 0 { String::new() } else { n.to_string() };
        let label: SharedString = format!("{}: {}", t.name, crate::format::plural(n, "room", "rooms")).into();
        Some(
            ListItem::new(("room-type", ix.row)).selected(selected).h_7().py_0().px_3().child(
                h_flex()
                    .id(("room-type-row", ix.row))
                    .test_support()
                    .aria_label(label)
                    .w_full()
                    .gap_2()
                    .child(div().size_3().flex_none().bg(swatch(ix.row, cx)).border_1().border_color(theme.border))
                    .child(div().flex_1().min_w_0().truncate().child(crate::format::ltr(&t.name)))
                    .child(
                        div()
                            .flex_none()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .font_features(crate::rooms::tnum())
                            .child(count),
                    ),
            ),
        )
    }

    fn set_selected_index(&mut self, ix: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        self.rooms.update(cx, |r, cx| r.select_type(ix.map(|ix| ix.row), cx));
        cx.notify();
    }

    fn render_empty(&mut self, _: &mut Window, _: &mut Context<ListState<Self>>) -> impl IntoElement {
        div()
    }
}

/// The fields of one finish.
struct FinishFields {
    item: Entity<InputState>,
    /// The item list's items, offered under the item's field.
    picks: Entity<ListState<ItemPicks>>,
    height: Entity<InputState>,
    height_error: bool,
}

/// The editor of the selected type: what it shows, so a change made
/// elsewhere (undo) can be told from the editor's own.
struct Editor {
    index: usize,
    shown: RoomType,
    name: Entity<InputState>,
    name_error: Option<&'static str>,
    finishes: Vec<FinishFields>,
    _subscriptions: Vec<Subscription>,
}

/// The Room types tab.
pub(crate) struct RoomTypes {
    rooms: Entity<Rooms>,
    list: Entity<ListState<TypeList>>,
    editor: Option<Editor>,
    /// A field to give the cursor once it is drawn: a field focused before
    /// it is on screen loses focus at the next frame.
    focus_next: Option<Entity<InputState>>,
    _observe: Subscription,
}

fn height_text(m: Measure) -> String {
    match m {
        Measure::Walls { height_m } => {
            crate::format::number(height_m, 2).trim_end_matches('0').trim_end_matches('.').to_string()
        }
        _ => String::new(),
    }
}

impl RoomTypes {
    pub fn new(rooms: Entity<Rooms>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| ListState::new(TypeList { rooms: rooms.clone() }, window, cx));
        let observe = cx.observe_in(&rooms, window, |this, _, window, cx| {
            this.list.update(cx, |_, cx| cx.notify());
            this.sync(window, cx);
            cx.notify();
        });
        let mut this = Self { rooms, list, editor: None, focus_next: None, _observe: observe };
        this.sync(window, cx);
        this
    }

    /// Show the selected type: build the editor when the type, or its
    /// number of finishes, changed; else refresh fields changed elsewhere.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rooms = self.rooms.read(cx);
        let Some((index, ty)) = rooms.selected_type().and_then(|i| rooms.setup().types.get(i).map(|t| (i, t.clone())))
        else {
            self.editor = None;
            return;
        };
        let rebuild = match &self.editor {
            Some(e) => e.index != index || e.finishes.len() != ty.finishes.len(),
            None => true,
        };
        if rebuild {
            self.editor = Some(self.build(index, ty, window, cx));
            return;
        }
        let Some(editor) = &mut self.editor else { return };
        if editor.shown == ty {
            return;
        }
        if editor.shown.name != ty.name {
            editor.name.update(cx, |s, cx| s.set_value(ty.name.clone(), window, cx));
            editor.name_error = None;
        }
        for (f, (fields, finish)) in editor.finishes.iter_mut().zip(&ty.finishes).enumerate() {
            let before = &editor.shown.finishes[f];
            if before.item != finish.item {
                fields.item.update(cx, |s, cx| s.set_value(finish.item.clone(), window, cx));
            }
            if before.measure != finish.measure {
                fields.height.update(cx, |s, cx| s.set_value(height_text(finish.measure), window, cx));
                fields.height_error = false;
            }
        }
        editor.shown = ty;
    }

    fn build(&self, index: usize, ty: RoomType, window: &mut Window, cx: &mut Context<Self>) -> Editor {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(ty.name.clone()));
        let mut subscriptions =
            vec![cx.subscribe_in(&name, window, move |this, state, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let text = state.read(cx).value().to_string();
                    let result = this.rooms.update(cx, |r, cx| r.rename_type(index, &text, cx));
                    if let Some(e) = &mut this.editor {
                        e.name_error = result.err();
                        if e.name_error.is_none() {
                            e.shown.name = text.trim().to_string();
                        }
                    }
                    cx.notify();
                }
                InputEvent::Blur => this.rooms.update(cx, |r, _| r.end_typing()),
                _ => {}
            })];
        let mut finishes = Vec::new();
        for (f, finish) in ty.finishes.iter().enumerate() {
            let item = cx.new(|cx| {
                InputState::new(window, cx).placeholder("Item, number first").default_value(finish.item.clone())
            });
            let picks = cx.new(|cx| ListState::new(ItemPicks::new(self.rooms.clone(), (index, f)), window, cx));
            let height = cx.new(|cx| InputState::new(window, cx).default_value(height_text(finish.measure)));
            subscriptions.push(cx.subscribe_in(
                &item,
                window,
                move |this, state, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        let text = state.read(cx).value().to_string();
                        if let Some(e) = &mut this.editor
                            && let Some(shown) = e.shown.finishes.get_mut(f)
                        {
                            shown.item = text.trim().to_string();
                        }
                        this.rooms.update(cx, |r, cx| r.set_item(index, f, &text, cx));
                    }
                    InputEvent::Blur => this.rooms.update(cx, |r, _| r.end_typing()),
                    _ => {}
                },
            ));
            subscriptions.push(cx.subscribe_in(&height, window, move |this, state, event: &InputEvent, _, cx| {
                match event {
                    InputEvent::Change => {
                        let text = state.read(cx).value().to_string();
                        let h = parse_height(&text);
                        if let Some(e) = &mut this.editor
                            && let Some(fields) = e.finishes.get_mut(f)
                        {
                            fields.height_error = h.is_none();
                            if let (Some(h), Some(shown)) = (h, e.shown.finishes.get_mut(f)) {
                                shown.measure = Measure::Walls { height_m: h };
                            }
                        }
                        if let Some(h) = h {
                            this.rooms.update(cx, |r, cx| r.set_height(index, f, h, cx));
                        }
                        cx.notify();
                    }
                    InputEvent::Blur => this.rooms.update(cx, |r, _| r.end_typing()),
                    _ => {}
                }
            }));
            finishes.push(FinishFields { item, picks, height, height_error: false });
        }
        Editor { index, shown: ty, name, name_error: None, finishes, _subscriptions: subscriptions }
    }

    /// Add a type and put the cursor in its name.
    pub fn add_type(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.rooms.update(cx, |r, cx| r.add_type(cx));
        self.list.update(cx, |l, cx| {
            l.set_selected_index(Some(IndexPath::new(ix)), window, cx);
            l.scroll_to_item(IndexPath::new(ix), gpui_kit::ScrollStrategy::Nearest, window, cx);
        });
        self.sync(window, cx);
        self.focus_next = self.editor.as_ref().map(|e| e.name.clone());
        cx.notify();
    }

    fn add_finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.editor.as_ref().map(|e| e.index) else { return };
        self.rooms.update(cx, |r, cx| r.add_finish(t, cx));
        self.sync(window, cx);
        self.focus_next = self.editor.as_ref().and_then(|e| e.finishes.last()).map(|f| f.item.clone());
        cx.notify();
    }

    /// The list, for F6 to focus.
    pub fn list(&self) -> Entity<ListState<TypeList>> {
        self.list.clone()
    }

    fn render_editor(&self, editor: &Editor, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, danger, warning) = (theme.muted_foreground, theme.danger, theme.warning);
        let state = self.rooms.read(cx);
        let measured = state.measured().is_some();
        // What each finish's item is in the item list, and what to check
        // about it: known before any room is measured.
        let list = state.setup().item_list.clone();
        let lines = finish_lines(state.setup());
        let t = editor.index;
        let finishes = editor.shown.finishes.iter().zip(&editor.finishes).enumerate().map(|(f, (finish, fields))| {
            let kind = MeasureKind::of(finish.measure);
            // The list's item the finish counts towards, whether or not it
            // is measured in that item's unit: its number and its unit.
            let listed = lines.line_of(finish).and_then(|line| match lines.lines[line].binding {
                Binding::Bound { row } | Binding::UnitDiffers { row } => match list.as_deref()?.rows.get(row)? {
                    BillRow::Item { number, unit, .. } => Some((number.clone(), unit.trim().to_string())),
                    _ => None,
                },
                _ => None,
            });
            let notes = lines.finish_notes(finish, list.as_deref());
            let rooms = self.rooms.downgrade();
            let in_unit = listed
                .as_ref()
                .map(|(number, unit)| (SharedString::from(format!("Item {number} is in {unit}")), unit_kind(unit)));
            let measure = Button::new(("finish-measure", f)).small().outline().label(kind.label()).dropdown_menu(
                move |mut menu, _, _| {
                    // The item's unit says which ways fit; the others stay,
                    // disabled, under a line that says why.
                    if let Some((why, _)) = &in_unit {
                        menu = menu.item(PopupMenuItem::label(why.clone()));
                    }
                    for k in MeasureKind::ALL {
                        let rooms = rooms.clone();
                        let fits = in_unit.as_ref().is_none_or(|(_, unit)| *unit == k.unit_kind());
                        menu = menu.item(PopupMenuItem::new(k.label()).checked(k == kind).disabled(!fits).on_click(
                            move |_, _, cx| {
                                if let Some(rooms) = rooms.upgrade() {
                                    rooms.update(cx, |r, cx| r.set_measure(t, f, k, cx));
                                }
                            },
                        ));
                    }
                    menu
                },
            );
            let walls = kind == MeasureKind::Walls;
            let mut item =
                Input::new(&fields.item).id(("finish-item", f)).small().aria_label("Item").list(&fields.picks);
            if let Some((_, unit)) = &listed {
                item = item.suffix(div().text_sm().text_color(muted).child(ltr(unit)));
            }
            let said: SharedString = notes.join(" ").into();
            v_flex()
                .id(("finish", f))
                .gap_1()
                .child(item)
                .when(!notes.is_empty(), |this| {
                    // An icon and words, never colour alone.
                    this.child(v_flex().id(("finish-notes", f)).test_support().aria_label(said).gap_1().children(
                        notes.iter().map(|note| {
                            h_flex()
                                .items_start()
                                .gap_1()
                                .text_sm()
                                .child(Icon::new(Lucide::TriangleAlert).small().flex_none().text_color(warning))
                                .child(div().flex_1().min_w_0().child(ltr(note)))
                        }),
                    ))
                })
                .child(
                    h_flex()
                        .gap_2()
                        .child(measure)
                        .when(walls, |this| {
                            this.child(div().w(rems(4.0)).child(
                                Input::new(&fields.height).id(("finish-height", f)).small().aria_label("Height (m)"),
                            ))
                            .child(div().text_sm().text_color(muted).child("m"))
                        })
                        .child(div().flex_1())
                        .child(
                            Button::new(("remove-finish", f))
                                .small()
                                .ghost()
                                .icon(Icon::new(Lucide::X))
                                .tooltip("Remove finish")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.rooms.update(cx, |r, cx| r.remove_finish(t, f, cx));
                                })),
                        ),
                )
                .when(walls && fields.height_error, |this| {
                    this.child(div().text_sm().text_color(danger).child("Enter a height in metres, such as 3.2."))
                })
        });
        v_flex()
            .id("room-type-editor")
            .test_support()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_3()
            .gap_3()
            .border_t_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_sm().child("Name"))
                    .child(Input::new(&editor.name).id("type-name").small().aria_label("Name"))
                    .when_some(editor.name_error, |this, e| this.child(div().text_sm().text_color(danger).child(e))),
            )
            .child(
                // Clicks on the plan give rooms the type (DESIGN §5.2d).
                h_flex().child(
                    Button::new("give-rooms-type")
                        .small()
                        .label("Give rooms this type")
                        .disabled(!measured)
                        .tooltip(if measured {
                            "Click rooms on the plan to give them this type"
                        } else {
                            "Detect the rooms in view first (Ctrl+R)"
                        })
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(crate::actions::GiveRoomsType), cx)),
                ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(div().text_sm().child("Finishes"))
                    .when(editor.shown.finishes.is_empty(), |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child("No finishes yet. Rooms of this type count towards no item."),
                        )
                    })
                    .children(finishes),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("add-finish")
                            .small()
                            .label("Add finish")
                            .on_click(cx.listener(|this, _, window, cx| this.add_finish(window, cx))),
                    )
                    .child(Button::new("delete-room-type").small().ghost().label("Delete room type").on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.rooms.update(cx, |r, cx| r.delete_type(t, cx));
                        }),
                    )),
            )
    }
}

impl Render for RoomTypes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(input) = self.focus_next.take() {
            // Next frame, once the field is drawn.
            cx.defer_in(window, move |_, window, cx| input.update(cx, |s, cx| s.focus(window, cx)));
        }
        let n = self.rooms.read(cx).setup().types.len();
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        // The item list the finishes count towards: its file and size, or
        // the way to get one.
        let item_list = match &self.rooms.read(cx).setup().item_list {
            None => h_flex()
                .gap_2()
                .child(
                    div()
                        .id("item-list")
                        .test_support()
                        .aria_label("No item list")
                        .text_color(muted)
                        .child("No item list"),
                )
                .child(
                    Button::new("import-item-list")
                        .small()
                        .label("Import item list…")
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(ImportItemList), cx)),
                ),
            Some(list) => {
                let name: SharedString = format!("Item list: {}", list.source).into();
                h_flex()
                    .gap_2()
                    .child(
                        div().id("item-list").test_support().aria_label(name.clone()).min_w_0().truncate().child(name),
                    )
                    .child(div().flex_none().text_color(muted).child(plural(list.counts()[3], "item", "items")))
                    .child(
                        Button::new("item-list-options")
                            .ghost()
                            .small()
                            .icon(Icon::new(Lucide::Ellipsis))
                            .accessibility_label("Item list options")
                            .tooltip("Item list options")
                            .dropdown_menu(|menu, _, _| {
                                menu.menu("Import item list…", Box::new(ImportItemList))
                                    .menu("Remove item list", Box::new(RemoveItemList))
                            }),
                    )
            }
        };
        let header = v_flex().px_3().py_2().gap_2().child(item_list).child(
            h_flex().child(
                Button::new("add-room-type")
                    .small()
                    .label("Add room type")
                    .on_click(cx.listener(|this, _, window, cx| this.add_type(window, cx))),
            ),
        );
        let body = if n == 0 {
            v_flex()
                .px_3()
                .gap_1()
                .child(div().child("No room types yet."))
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("A room type lists the finishes its rooms take, such as gypsum ceilings or wall tiles."),
                )
                .into_any_element()
        } else {
            let rows = n.min(LIST_ROWS) as f32;
            let editor = self.editor.as_ref().map(|e| self.render_editor(e, cx).into_any_element());
            v_flex()
                .flex_1()
                .min_h_0()
                .child(div().h(rems(1.75 * rows)).flex_none().child(List::new(&self.list)))
                .when(editor.is_none(), |this| {
                    this.child(
                        div()
                            .px_3()
                            .py_2()
                            .text_sm()
                            .text_color(muted)
                            .border_t_1()
                            .border_color(border)
                            .child("Select a room type to see its finishes."),
                    )
                })
                .children(editor)
                .into_any_element()
        };
        v_flex().id("room-types").test_support().size_full().child(header).child(body)
    }
}

mod chart;
mod model;

use iced::widget::{
    button, canvas, checkbox, column, container, horizontal_rule, pick_list, row, scrollable,
    text, text_input, Space,
};
use iced::{Alignment, Color, Element, Length, Subscription, Task, Theme};
use std::path::PathBuf;

use chart::{color_for, ComparisonChart, GraphKind};
use model::{
    collect_operations, delta_percent, load_result_file, LoadedResult, MetricCategory, StatMetric,
};

pub fn main() -> iced::Result {
    let initial_paths: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();

    iced::application("Result Compare", App::update, App::view)
        .subscription(App::subscription)
        .theme(App::theme)
        .window_size((1280.0, 820.0))
        .run_with(move || App::new(initial_paths))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewTab {
    Overview,
    Table,
    Chart,
}

impl ViewTab {
    fn label(self) -> &'static str {
        match self {
            ViewTab::Overview => "Overview",
            ViewTab::Table => "Operations Table",
            ViewTab::Chart => "Graphs",
        }
    }
}

#[derive(Debug, Clone)]
enum Message {
    OpenFileDialog,
    FilesPicked(Vec<PathBuf>),
    FilesDropped(Vec<PathBuf>),
    SetBaseline(usize),
    ToggleVisible(usize, bool),
    RemoveResult(usize),
    ClearAll,
    SelectTab(ViewTab),
    SelectGraphKind(GraphKind),
    SelectGraphOp(String),
    SelectCategory(MetricCategory),
    SelectMetric(StatMetric),
    ToggleDeltas(bool),
    FilterChanged(String),
    ToggleTheme,
    DismissError,
}

struct App {
    results: Vec<LoadedResult>,
    next_id: usize,
    baseline_id: Option<usize>,
    active_tab: ViewTab,
    graph_kind: GraphKind,
    selected_graph_op: Option<String>,
    category: MetricCategory,
    metric: StatMetric,
    show_deltas: bool,
    filter: String,
    is_dark: bool,
    error_message: Option<String>,
}

impl App {
    fn new(initial_paths: Vec<PathBuf>) -> (Self, Task<Message>) {
        let mut app = Self {
            results: Vec::new(),
            next_id: 1,
            baseline_id: None,
            active_tab: ViewTab::Table,
            graph_kind: GraphKind::BarChart,
            selected_graph_op: None,
            category: MetricCategory::LatencyMs,
            metric: StatMetric::P99,
            show_deltas: true,
            filter: String::new(),
            is_dark: true,
            error_message: None,
        };
        if !initial_paths.is_empty() {
            app.add_files(initial_paths);
        }
        (app, Task::none())
    }

    fn theme(&self) -> Theme {
        if self.is_dark {
            Theme::TokyoNight
        } else {
            Theme::Light
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        iced::event::listen_with(|event, _status, _id| {
            if let iced::Event::Window(iced::window::Event::FileDropped(path)) = event {
                Some(Message::FilesDropped(vec![path]))
            } else {
                None
            }
        })
    }

    fn add_files(&mut self, paths: Vec<PathBuf>) {
        let mut errors = Vec::new();
        for path in paths {
            match load_result_file(&path) {
                Ok(entries) => {
                    for (label, summary) in entries {
                        let id = self.next_id;
                        self.next_id += 1;
                        let color_index = id - 1;
                        self.results.push(LoadedResult {
                            id,
                            label,
                            color_index,
                            visible: true,
                            summary,
                        });
                        if self.baseline_id.is_none() {
                            self.baseline_id = Some(id);
                        }
                    }
                }
                Err(err) => errors.push(err),
            }
        }
        if !errors.is_empty() {
            self.error_message = Some(errors.join(" | "));
        } else {
            self.error_message = None;
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::OpenFileDialog => {
                return Task::perform(
                    async {
                        let files = rfd::AsyncFileDialog::new()
                            .set_title("Add Benchmark Result JSON")
                            .add_filter("JSON files", &["json"])
                            .add_filter("All files", &["*"])
                            .pick_files()
                            .await;
                        files
                            .map(|list| list.into_iter().map(|f| f.path().to_path_buf()).collect())
                            .unwrap_or_default()
                    },
                    Message::FilesPicked,
                );
            }
            Message::FilesPicked(paths) | Message::FilesDropped(paths) => {
                if !paths.is_empty() {
                    self.add_files(paths);
                }
            }
            Message::SetBaseline(id) => {
                self.baseline_id = Some(id);
            }
            Message::ToggleVisible(id, visible) => {
                if let Some(res) = self.results.iter_mut().find(|r| r.id == id) {
                    res.visible = visible;
                }
            }
            Message::RemoveResult(id) => {
                self.results.retain(|r| r.id != id);
                if self.baseline_id == Some(id) {
                    self.baseline_id = self.results.first().map(|r| r.id);
                }
            }
            Message::ClearAll => {
                self.results.clear();
                self.baseline_id = None;
                self.error_message = None;
            }
            Message::SelectTab(tab) => {
                self.active_tab = tab;
            }
            Message::SelectGraphKind(kind) => {
                self.graph_kind = kind;
            }
            Message::SelectGraphOp(op) => {
                self.selected_graph_op = Some(op);
            }
            Message::SelectCategory(cat) => {
                self.category = cat;
            }
            Message::SelectMetric(metric) => {
                self.metric = metric;
            }
            Message::ToggleDeltas(show) => {
                self.show_deltas = show;
            }
            Message::FilterChanged(val) => {
                self.filter = val;
            }
            Message::ToggleTheme => {
                self.is_dark = !self.is_dark;
            }
            Message::DismissError => {
                self.error_message = None;
            }
        }
        Task::none()
    }

    fn visible_results(&self) -> Vec<&LoadedResult> {
        self.results.iter().filter(|r| r.visible).collect()
    }

    fn baseline_result(&self) -> Option<&LoadedResult> {
        self.baseline_id
            .and_then(|id| self.results.iter().find(|r| r.id == id && r.visible))
            .or_else(|| self.results.iter().find(|r| r.visible))
    }

    fn view(&self) -> Element<'_, Message> {
        let toolbar = self.view_toolbar();

        let mut content = column![toolbar, horizontal_rule(1)].spacing(10).padding(14);

        if let Some(err) = &self.error_message {
            let err_banner = container(
                row![
                    text(format!("Error: {err}"))
                        .size(13)
                        .color(Color::from_rgb(1.0, 0.45, 0.45)),
                    Space::with_width(Length::Fill),
                    button(text("Dismiss").size(12))
                        .on_press(Message::DismissError)
                        .style(button::secondary),
                ]
                .align_y(Alignment::Center)
                .spacing(10),
            )
            .padding(8)
            .width(Length::Fill)
            .style(container::bordered_box);
            content = content.push(err_banner);
        }

        if self.results.is_empty() {
            content = content.push(self.view_empty_state());
        } else {
            content = content.push(self.view_loaded_strip());
            content = content.push(horizontal_rule(1));

            let visible = self.visible_results();
            if visible.is_empty() {
                content = content.push(
                    container(
                        text("All loaded results are hidden. Check at least one result above to compare.")
                            .size(15),
                    )
                    .padding(40)
                    .center_x(Length::Fill),
                );
            } else {
                let body = match self.active_tab {
                    ViewTab::Overview => self.view_overview(&visible),
                    ViewTab::Table => self.view_table(&visible),
                    ViewTab::Chart => self.view_chart(&visible),
                };
                content = content.push(body);
            }
        }

        content.into()
    }

    fn view_toolbar(&self) -> Element<'_, Message> {
        let title = text("Result Compare").size(20);

        let add_btn = button(text("+ Add JSON...").size(14))
            .on_press(Message::OpenFileDialog)
            .style(button::primary);

        let mut clear_btn = button(text("Clear All").size(13)).style(button::secondary);
        if !self.results.is_empty() {
            clear_btn = clear_btn.on_press(Message::ClearAll);
        }

        let tab_btn = |tab: ViewTab| {
            let btn = button(text(tab.label()).size(13)).on_press(Message::SelectTab(tab));
            if self.active_tab == tab {
                btn.style(button::primary)
            } else {
                btn.style(button::secondary)
            }
        };

        let tabs = row![
            tab_btn(ViewTab::Overview),
            tab_btn(ViewTab::Table),
            tab_btn(ViewTab::Chart),
        ]
        .spacing(6);

        let theme_label = if self.is_dark { "Light" } else { "Dark" };
        let theme_btn = button(text(theme_label).size(13))
            .on_press(Message::ToggleTheme)
            .style(button::secondary);

        row![
            title,
            Space::with_width(12),
            add_btn,
            clear_btn,
            Space::with_width(Length::Fill),
            tabs,
            Space::with_width(12),
            theme_btn,
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
    }

    fn view_empty_state(&self) -> Element<'_, Message> {
        let box_content = column![
            text("No result JSON files loaded").size(22),
            text("Open a benchmark result JSON file, then add more files to compare them side by side without removing previous ones.")
                .size(14),
            text("Tip: You can select multiple files at once, or drag & drop .json files onto this window.")
                .size(12)
                .color(Color::from_rgb(0.60, 0.65, 0.72)),
            Space::with_height(8),
            button(text("+ Open Result JSON...").size(15))
                .on_press(Message::OpenFileDialog)
                .padding([10, 20])
                .style(button::primary),
        ]
        .spacing(10)
        .align_x(Alignment::Center);

        container(box_content)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    }

    fn view_loaded_strip(&self) -> Element<'_, Message> {
        let mut cards = row![].spacing(8);

        for res in &self.results {
            let is_baseline = self.baseline_id == Some(res.id);
            let dot_color = color_for(res.color_index);

            let dot = container(Space::with_width(10).height(10)).style(move |_theme| {
                container::Style {
                    background: Some(dot_color.into()),
                    border: iced::Border {
                        radius: 5.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            });

            let status_ok = res.summary.failure_rate_ok() && res.summary.dropped_iterations == 0;
            let status_badge = text(if status_ok { "OK" } else { "WARN" })
                .size(11)
                .color(if status_ok {
                    Color::from_rgb(0.30, 0.82, 0.50)
                } else {
                    Color::from_rgb(0.95, 0.45, 0.40)
                });

            let base_btn = button(text(if is_baseline { "Baseline" } else { "Set Base" }).size(11))
                .on_press(Message::SetBaseline(res.id))
                .padding([2, 6])
                .style(if is_baseline {
                    button::primary
                } else {
                    button::secondary
                });

            let remove_btn = button(text("×").size(13))
                .on_press(Message::RemoveResult(res.id))
                .padding([1, 6])
                .style(button::danger);

            let header = row![
                checkbox("", res.visible)
                    .on_toggle(move |v| Message::ToggleVisible(res.id, v))
                    .size(14),
                dot,
                text(&res.label).size(13),
                status_badge,
                Space::with_width(8),
                base_btn,
                remove_btn,
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            let meta = text(res.short_meta())
                .size(11)
                .color(Color::from_rgb(0.58, 0.63, 0.70));

            let card = container(column![header, meta].spacing(4))
                .padding(8)
                .style(container::bordered_box);

            cards = cards.push(card);
        }

        scrollable(cards)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new(),
            ))
            .width(Length::Fill)
            .into()
    }

    fn view_overview<'a>(&'a self, visible: &[&'a LoadedResult]) -> Element<'a, Message> {
        let baseline = self.baseline_result();

        let label_col_w = 190.0;
        let val_col_w = 180.0;

        let mut header_row = row![container(text("Metric").size(13)).width(label_col_w)].spacing(8);
        for res in visible {
            let is_base = baseline.is_some_and(|b| b.id == res.id);
            let title = if is_base {
                format!("{} (Base)", res.label)
            } else {
                res.label.clone()
            };
            header_row = header_row.push(
                container(text(title).size(13).color(color_for(res.color_index))).width(val_col_w),
            );
        }

        let total_w = label_col_w + (visible.len() as f32) * (val_col_w + 8.0);
        let mut rows_col = column![
            header_row,
            container(horizontal_rule(1)).width(Length::Fixed(total_w)),
        ]
        .spacing(6);

        let add_row = |col_acc: iced::widget::Column<'a, Message>,
                       name: &'static str,
                       cells: Vec<Element<'a, Message>>| {
            let mut r = row![container(text(name).size(13)).width(label_col_w)].spacing(8);
            for c in cells {
                r = r.push(container(c).width(val_col_w));
            }
            col_acc.push(r)
        };

        rows_col = add_row(
            rows_col,
            "Workload",
            visible
                .iter()
                .map(|r| text(&r.summary.workload).size(13).into())
                .collect(),
        );
        rows_col = add_row(
            rows_col,
            "Phase",
            visible
                .iter()
                .map(|r| text(&r.summary.phase).size(13).into())
                .collect(),
        );
        rows_col = add_row(
            rows_col,
            "Duration (s)",
            visible
                .iter()
                .map(|r| text(format!("{}s", r.summary.seconds)).size(13).into())
                .collect(),
        );
        rows_col = add_row(
            rows_col,
            "Offered RPS",
            visible
                .iter()
                .map(|r| text(format!("{:.1}", r.summary.offered_rps)).size(13).into())
                .collect(),
        );
        rows_col = add_row(
            rows_col,
            "Achieved RPS",
            visible
                .iter()
                .map(|r| {
                    let val = r.summary.achieved_rps;
                    let base_val = baseline.map(|b| b.summary.achieved_rps);
                    let is_base = baseline.is_some_and(|b| b.id == r.id);
                    if !is_base {
                        if let Some(bv) = base_val {
                            if let Some(pct) = delta_percent(val, bv) {
                                let color = delta_color(pct, true);
                                return row![
                                    text(format!("{val:.2}")).size(13),
                                    text(format!(" ({pct:+.1}%)")).size(12).color(color),
                                ]
                                .into();
                            }
                        }
                    }
                    text(format!("{val:.2}")).size(13).into()
                })
                .collect(),
        );
        rows_col = add_row(
            rows_col,
            "Completed Requests",
            visible
                .iter()
                .map(|r| text(format!("{}", r.summary.completed)).size(13).into())
                .collect(),
        );
        rows_col = add_row(
            rows_col,
            "Unexpected Failure Rate",
            visible
                .iter()
                .map(|r| {
                    let rate = r.summary.unexpected_failure_rate;
                    let (label, color) = match rate {
                        Some(v) if v < 0.001 => {
                            (format!("{:.3}%", v * 100.0), Color::from_rgb(0.30, 0.82, 0.50))
                        }
                        Some(v) => (format!("{:.3}%", v * 100.0), Color::from_rgb(0.95, 0.40, 0.40)),
                        None => ("N/A".to_string(), Color::from_rgb(0.65, 0.65, 0.65)),
                    };
                    text(label).size(13).color(color).into()
                })
                .collect(),
        );
        rows_col = add_row(
            rows_col,
            "Dropped Iterations",
            visible
                .iter()
                .map(|r| {
                    let drops = r.summary.dropped_iterations;
                    let color = if drops == 0 {
                        Color::from_rgb(0.30, 0.82, 0.50)
                    } else {
                        Color::from_rgb(0.95, 0.40, 0.40)
                    };
                    text(format!("{drops}")).size(13).color(color).into()
                })
                .collect(),
        );
        rows_col = add_row(
            rows_col,
            "Diagnostics",
            visible
                .iter()
                .map(|r| {
                    text(if r.summary.diagnostics { "enabled" } else { "off" })
                        .size(13)
                        .into()
                })
                .collect(),
        );
        rows_col = add_row(
            rows_col,
            "P99 Targets Passed",
            visible
                .iter()
                .map(|r| {
                    let mut total = 0usize;
                    let mut passed = 0usize;
                    for op in r.summary.operations.values() {
                        if let Some(ok) = op.p99_passes_target() {
                            total += 1;
                            if ok {
                                passed += 1;
                            }
                        }
                    }
                    let color = if total == 0 {
                        Color::from_rgb(0.65, 0.65, 0.65)
                    } else if passed == total {
                        Color::from_rgb(0.30, 0.82, 0.50)
                    } else {
                        Color::from_rgb(0.95, 0.40, 0.40)
                    };
                    text(format!("{passed} / {total}")).size(13).color(color).into()
                })
                .collect(),
        );

        scrollable(container(rows_col).padding(8).width(Length::Fixed(total_w + 16.0)))
            .direction(scrollable::Direction::Both {
                vertical: scrollable::Scrollbar::new(),
                horizontal: scrollable::Scrollbar::new(),
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_controls(&self) -> Element<'_, Message> {
        let cat_picker = pick_list(
            &MetricCategory::ALL[..],
            Some(self.category),
            Message::SelectCategory,
        )
        .text_size(13);

        let metric_picker = pick_list(
            &StatMetric::ALL[..],
            Some(self.metric),
            Message::SelectMetric,
        )
        .text_size(13);

        let filter_input = text_input("Filter operations...", &self.filter)
            .on_input(Message::FilterChanged)
            .size(13)
            .width(200);

        let delta_toggle = checkbox("Show deltas vs baseline", self.show_deltas)
            .on_toggle(Message::ToggleDeltas)
            .size(15);

        row![
            text("Category:").size(13),
            cat_picker,
            Space::with_width(8),
            text("Metric:").size(13),
            metric_picker,
            Space::with_width(8),
            filter_input,
            Space::with_width(Length::Fill),
            delta_toggle,
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into()
    }

    fn filtered_operations(&self, visible: &[&LoadedResult]) -> Vec<String> {
        let needle = self.filter.trim().to_lowercase();
        collect_operations(visible)
            .into_iter()
            .filter(|op| needle.is_empty() || op.to_lowercase().contains(&needle))
            .collect()
    }

    fn view_table<'a>(&'a self, visible: &[&'a LoadedResult]) -> Element<'a, Message> {
        let controls = self.view_controls();
        let ops = self.filtered_operations(visible);
        let baseline = self.baseline_result();

        let op_col_w = 155.0;
        let target_col_w = 80.0;
        let val_col_w = 185.0;

        let mut header = row![
            container(text("Operation").size(13)).width(op_col_w),
            container(text("Target ms").size(13)).width(target_col_w),
        ]
        .spacing(8);

        for res in visible {
            let is_base = baseline.is_some_and(|b| b.id == res.id);
            let title = if is_base {
                format!("{} (Base)", res.label)
            } else {
                res.label.clone()
            };
            header = header.push(
                container(text(title).size(13).color(color_for(res.color_index))).width(val_col_w),
            );
        }

        let total_w = op_col_w + 8.0 + target_col_w + (visible.len() as f32) * (val_col_w + 8.0);
        let mut table_rows = column![
            header,
            container(horizontal_rule(1)).width(Length::Fixed(total_w)),
        ]
        .spacing(6);

        for op_name in ops {
            let target_ms = visible
                .iter()
                .find_map(|r| r.summary.operations.get(&op_name).map(|o| o.target_ms))
                .unwrap_or(0.0);

            let base_val = baseline.and_then(|b| {
                b.summary
                    .operations
                    .get(&op_name)
                    .and_then(|o| o.stats_for(self.category))
                    .map(|s| s.get(self.metric))
            });

            let mut r = row![
                container(text(op_name.clone()).size(13)).width(op_col_w),
                container(text(if target_ms > 0.0 {
                    format!("{target_ms:.0}")
                } else {
                    "—".to_string()
                })
                .size(13))
                .width(target_col_w),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            for res in visible {
                let is_base = baseline.is_some_and(|b| b.id == res.id);
                let cell: Element<'a, Message> = match res.summary.operations.get(&op_name) {
                    Some(op_stats) => match op_stats.stats_for(self.category) {
                        Some(stats) => {
                            let val = stats.get(self.metric);
                            let unit = self.category.unit();
                            let val_color = if self.category == MetricCategory::LatencyMs
                                && self.metric == StatMetric::P99
                                && op_stats.samples > 0
                                && op_stats.target_ms > 0.0
                                && val >= op_stats.target_ms
                            {
                                Color::from_rgb(0.95, 0.40, 0.40)
                            } else if self.is_dark {
                                Color::from_rgb(0.92, 0.94, 0.97)
                            } else {
                                Color::from_rgb(0.12, 0.14, 0.18)
                            };

                            let mut cell_row =
                                row![text(format!("{val:.2} {unit}")).size(13).color(val_color)]
                                    .spacing(4)
                                    .align_y(Alignment::Center);

                            if self.show_deltas && !is_base {
                                if let Some(bv) = base_val {
                                    if let Some(pct) = delta_percent(val, bv) {
                                        let dc = delta_color(pct, false);
                                        cell_row = cell_row
                                            .push(text(format!("({pct:+.1}%)")).size(12).color(dc));
                                    }
                                }
                            }
                            cell_row.into()
                        }
                        None => text("— (no diag)")
                            .size(12)
                            .color(Color::from_rgb(0.55, 0.58, 0.64))
                            .into(),
                    },
                    None => text("—")
                        .size(13)
                        .color(Color::from_rgb(0.55, 0.58, 0.64))
                        .into(),
                };

                r = r.push(container(cell).width(val_col_w));
            }

            table_rows = table_rows.push(r);
        }

        let scroll_table = scrollable(
            container(table_rows)
                .padding(8)
                .width(Length::Fixed(total_w + 16.0)),
        )
            .direction(scrollable::Direction::Both {
                vertical: scrollable::Scrollbar::new(),
                horizontal: scrollable::Scrollbar::new(),
            })
            .width(Length::Fill)
            .height(Length::Fill);

        column![controls, horizontal_rule(1), scroll_table]
            .spacing(8)
            .into()
    }

    fn view_chart<'a>(&'a self, visible: &[&'a LoadedResult]) -> Element<'a, Message> {
        let ops = self.filtered_operations(visible);

        let graph_picker = pick_list(
            &GraphKind::ALL[..],
            Some(self.graph_kind),
            Message::SelectGraphKind,
        )
        .text_size(13);

        let mut graph_controls = row![
            text("Graph:").size(13),
            graph_picker,
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        let selected_op = self
            .selected_graph_op
            .as_ref()
            .filter(|op| ops.contains(op))
            .cloned()
            .or_else(|| ops.first().cloned());

        if self.graph_kind == GraphKind::PercentileCurve && !ops.is_empty() {
            let op_picker = pick_list(ops.clone(), selected_op.clone(), Message::SelectGraphOp)
                .text_size(13);
            graph_controls = graph_controls
                .push(Space::with_width(8))
                .push(text("Operation:").size(13))
                .push(op_picker);
        }

        if self.graph_kind != GraphKind::Throughput {
            let cat_picker = pick_list(
                &MetricCategory::ALL[..],
                Some(self.category),
                Message::SelectCategory,
            )
            .text_size(13);
            graph_controls = graph_controls
                .push(Space::with_width(8))
                .push(text("Category:").size(13))
                .push(cat_picker);

            if self.graph_kind == GraphKind::BarChart {
                let metric_picker = pick_list(
                    &StatMetric::ALL[..],
                    Some(self.metric),
                    Message::SelectMetric,
                )
                .text_size(13);
                graph_controls = graph_controls
                    .push(Space::with_width(8))
                    .push(text("Metric:").size(13))
                    .push(metric_picker);
            }
        }

        if self.graph_kind == GraphKind::BarChart {
            let filter_input = text_input("Filter operations...", &self.filter)
                .on_input(Message::FilterChanged)
                .size(13)
                .width(180);
            graph_controls = graph_controls
                .push(Space::with_width(Length::Fill))
                .push(filter_input);
        }

        let mut legend = row![].spacing(16);
        for res in visible {
            let dot_color = color_for(res.color_index);
            let dot = container(Space::with_width(10).height(10)).style(move |_theme| {
                container::Style {
                    background: Some(dot_color.into()),
                    border: iced::Border {
                        radius: 2.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            });
            legend = legend.push(
                row![dot, text(&res.label).size(12)]
                    .spacing(6)
                    .align_y(Alignment::Center),
            );
        }

        let chart_program = ComparisonChart {
            kind: self.graph_kind,
            results: visible.iter().map(|r| (*r).clone()).collect(),
            operations: ops,
            selected_op,
            category: self.category,
            metric: self.metric,
            is_dark: self.is_dark,
        };
        let chart_height = chart_program.required_height();

        let chart_canvas = canvas(chart_program)
            .width(Length::Fill)
            .height(Length::Fixed(chart_height));

        let scroll_chart = scrollable(chart_canvas)
            .width(Length::Fill)
            .height(Length::Fill);

        column![graph_controls, legend, horizontal_rule(1), scroll_chart]
            .spacing(8)
            .into()
    }
}

/// Color for percentage delta:
/// - `higher_is_better == false` (e.g. latency, queries): negative delta is green, positive is red.
/// - `higher_is_better == true` (e.g. achieved RPS): positive delta is green, negative is red.
fn delta_color(pct: f64, higher_is_better: bool) -> Color {
    let neutral = Color::from_rgb(0.65, 0.68, 0.72);
    if pct.abs() < 0.05 {
        return neutral;
    }
    let is_good = if higher_is_better {
        pct > 0.0
    } else {
        pct < 0.0
    };
    if is_good {
        Color::from_rgb(0.30, 0.82, 0.50)
    } else {
        Color::from_rgb(0.95, 0.42, 0.42)
    }
}

impl std::fmt::Display for MetricCategory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

impl std::fmt::Display for StatMetric {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

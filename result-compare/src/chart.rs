use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

use crate::model::{LoadedResult, MetricCategory, StatMetric};

pub const PALETTE: [Color; 8] = [
    Color::from_rgb(0.31, 0.62, 0.98), // Blue
    Color::from_rgb(0.95, 0.55, 0.24), // Orange
    Color::from_rgb(0.30, 0.80, 0.52), // Green
    Color::from_rgb(0.84, 0.42, 0.86), // Purple
    Color::from_rgb(0.94, 0.35, 0.42), // Red
    Color::from_rgb(0.24, 0.80, 0.82), // Cyan
    Color::from_rgb(0.93, 0.78, 0.26), // Yellow
    Color::from_rgb(0.65, 0.70, 0.78), // Slate
];

pub fn color_for(index: usize) -> Color {
    PALETTE[index % PALETTE.len()]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphKind {
    BarChart,
    PercentileCurve,
    Throughput,
}

impl GraphKind {
    pub const ALL: [GraphKind; 3] = [
        GraphKind::BarChart,
        GraphKind::PercentileCurve,
        GraphKind::Throughput,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GraphKind::BarChart => "Bar Chart (Operations)",
            GraphKind::PercentileCurve => "Line Graph (Percentile Curve)",
            GraphKind::Throughput => "Throughput Graph (RPS)",
        }
    }
}

impl std::fmt::Display for GraphKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

pub struct ComparisonChart {
    pub kind: GraphKind,
    pub results: Vec<LoadedResult>,
    pub operations: Vec<String>,
    pub selected_op: Option<String>,
    pub category: MetricCategory,
    pub metric: StatMetric,
    pub is_dark: bool,
}

impl ComparisonChart {
    pub fn required_height(&self) -> f32 {
        match self.kind {
            GraphKind::BarChart => {
                let per_result = 20.0;
                let group_padding = 22.0;
                let group_height = (self.results.len().max(1) as f32) * per_result + group_padding;
                (self.operations.len() as f32 * group_height + 40.0).max(260.0)
            }
            GraphKind::PercentileCurve | GraphKind::Throughput => 440.0,
        }
    }

    fn colors(&self) -> (Color, Color, Color) {
        if self.is_dark {
            (
                Color::from_rgb(0.90, 0.92, 0.95),
                Color::from_rgb(0.55, 0.60, 0.68),
                Color::from_rgba(1.0, 1.0, 1.0, 0.09),
            )
        } else {
            (
                Color::from_rgb(0.15, 0.17, 0.20),
                Color::from_rgb(0.45, 0.48, 0.54),
                Color::from_rgba(0.0, 0.0, 0.0, 0.09),
            )
        }
    }

    fn draw_bar_chart(&self, frame: &mut Frame, bounds: Rectangle) {
        let (text_color, muted_color, grid_color) = self.colors();
        if self.operations.is_empty() || self.results.is_empty() {
            return;
        }

        let left_margin = 165.0;
        let right_margin = 95.0;
        let top_margin = 26.0;
        let chart_width = (bounds.width - left_margin - right_margin).max(120.0);

        let mut max_val: f64 = 0.0;
        for op_name in &self.operations {
            for res in &self.results {
                if let Some(op) = res.summary.operations.get(op_name) {
                    if let Some(stats) = op.stats_for(self.category) {
                        max_val = max_val.max(stats.get(self.metric));
                    }
                }
            }
        }
        let scale_max = if max_val <= 0.0 { 1.0 } else { max_val * 1.1 };

        for i in 0..=4 {
            let frac = i as f32 / 4.0;
            let x = left_margin + chart_width * frac;
            let line = Path::line(
                Point::new(x, top_margin),
                Point::new(x, bounds.height - 10.0),
            );
            frame.stroke(
                &line,
                Stroke::default().with_color(grid_color).with_width(1.0),
            );

            let tick_val = scale_max * (frac as f64);
            frame.fill_text(Text {
                content: format!("{tick_val:.1}"),
                position: Point::new(x - 12.0, 6.0),
                color: muted_color,
                size: 11.0.into(),
                ..Text::default()
            });
        }

        let bar_height = 14.0;
        let bar_gap = 6.0;
        let per_result = bar_height + bar_gap;
        let group_padding = 22.0;
        let mut y = top_margin + 8.0;

        for op_name in &self.operations {
            let group_height = (self.results.len() as f32) * per_result;
            frame.fill_text(Text {
                content: op_name.clone(),
                position: Point::new(8.0, y + (group_height - 14.0).max(0.0) * 0.5),
                color: text_color,
                size: 13.0.into(),
                ..Text::default()
            });

            if self.category == MetricCategory::LatencyMs && self.metric == StatMetric::P99 {
                if let Some(target_ms) = self
                    .results
                    .iter()
                    .find_map(|r| r.summary.operations.get(op_name).map(|o| o.target_ms))
                    .filter(|&t| t > 0.0 && t <= scale_max)
                {
                    let tx = left_margin + ((target_ms / scale_max) as f32) * chart_width;
                    let target_line =
                        Path::line(Point::new(tx, y - 2.0), Point::new(tx, y + group_height));
                    frame.stroke(
                        &target_line,
                        Stroke::default()
                            .with_color(Color::from_rgba(0.95, 0.35, 0.35, 0.70))
                            .with_width(1.5),
                    );
                }
            }

            for (idx, res) in self.results.iter().enumerate() {
                let bar_y = y + (idx as f32) * per_result;
                let val = res
                    .summary
                    .operations
                    .get(op_name)
                    .and_then(|o| o.stats_for(self.category))
                    .map(|s| s.get(self.metric))
                    .unwrap_or(0.0);

                let width = ((val / scale_max) as f32 * chart_width).max(2.0);
                frame.fill_rectangle(
                    Point::new(left_margin, bar_y),
                    Size::new(width, bar_height),
                    color_for(res.color_index),
                );

                frame.fill_text(Text {
                    content: format!("{val:.2} {}", self.category.unit()),
                    position: Point::new(left_margin + width + 6.0, bar_y),
                    color: muted_color,
                    size: 11.0.into(),
                    ..Text::default()
                });
            }

            y += group_height + group_padding;
            let sep = Path::line(
                Point::new(8.0, y - group_padding * 0.5),
                Point::new(bounds.width - 8.0, y - group_padding * 0.5),
            );
            frame.stroke(
                &sep,
                Stroke::default().with_color(grid_color).with_width(1.0),
            );
        }
    }

    fn draw_percentile_curve(&self, frame: &mut Frame, bounds: Rectangle) {
        let (text_color, muted_color, grid_color) = self.colors();
        let Some(op_name) = self
            .selected_op
            .as_ref()
            .or_else(|| self.operations.first())
        else {
            return;
        };

        let left_margin = 72.0;
        let right_margin = 40.0;
        let top_margin = 36.0;
        let bottom_margin = 44.0;
        let plot_w = (bounds.width - left_margin - right_margin).max(160.0);
        let plot_h = (bounds.height - top_margin - bottom_margin).max(160.0);

        let points_metrics = [
            StatMetric::Avg,
            StatMetric::P50,
            StatMetric::P95,
            StatMetric::P99,
            StatMetric::Max,
        ];

        let mut max_val: f64 = 0.0;
        for res in &self.results {
            if let Some(stats) = res
                .summary
                .operations
                .get(op_name)
                .and_then(|o| o.stats_for(self.category))
            {
                for m in points_metrics {
                    max_val = max_val.max(stats.get(m));
                }
            }
        }
        let scale_max = if max_val <= 0.0 { 1.0 } else { max_val * 1.12 };

        // Title
        frame.fill_text(Text {
            content: format!("{op_name} — {} Percentile Curve", self.category.label()),
            position: Point::new(left_margin, 8.0),
            color: text_color,
            size: 14.0.into(),
            ..Text::default()
        });

        // Horizontal Y grid lines
        for i in 0..=4 {
            let frac = i as f32 / 4.0;
            let y = top_margin + plot_h * (1.0 - frac);
            let line = Path::line(
                Point::new(left_margin, y),
                Point::new(left_margin + plot_w, y),
            );
            frame.stroke(
                &line,
                Stroke::default().with_color(grid_color).with_width(1.0),
            );

            let val = scale_max * (frac as f64);
            frame.fill_text(Text {
                content: format!("{val:.1} {}", self.category.unit()),
                position: Point::new(6.0, y - 7.0),
                color: muted_color,
                size: 11.0.into(),
                ..Text::default()
            });
        }

        // X axis labels & vertical grid lines
        let step_x = plot_w / ((points_metrics.len() - 1) as f32);
        for (i, m) in points_metrics.iter().enumerate() {
            let x = left_margin + step_x * (i as f32);
            let vline = Path::line(
                Point::new(x, top_margin),
                Point::new(x, top_margin + plot_h),
            );
            frame.stroke(
                &vline,
                Stroke::default().with_color(grid_color).with_width(1.0),
            );
            frame.fill_text(Text {
                content: m.label().to_string(),
                position: Point::new(x - 12.0, top_margin + plot_h + 10.0),
                color: text_color,
                size: 12.0.into(),
                ..Text::default()
            });
        }

        // Target line if LatencyMs
        if self.category == MetricCategory::LatencyMs {
            if let Some(target_ms) = self
                .results
                .iter()
                .find_map(|r| r.summary.operations.get(op_name).map(|o| o.target_ms))
                .filter(|&t| t > 0.0 && t <= scale_max)
            {
                let ty = top_margin + plot_h * (1.0 - (target_ms / scale_max) as f32);
                let tline = Path::line(
                    Point::new(left_margin, ty),
                    Point::new(left_margin + plot_w, ty),
                );
                frame.stroke(
                    &tline,
                    Stroke::default()
                        .with_color(Color::from_rgba(0.95, 0.35, 0.35, 0.70))
                        .with_width(1.5),
                );
                frame.fill_text(Text {
                    content: format!("P99 target: {target_ms:.0} ms"),
                    position: Point::new(left_margin + 8.0, ty - 16.0),
                    color: Color::from_rgb(0.95, 0.45, 0.45),
                    size: 11.0.into(),
                    ..Text::default()
                });
            }
        }

        // Plot each result's polyline
        for res in &self.results {
            let Some(stats) = res
                .summary
                .operations
                .get(op_name)
                .and_then(|o| o.stats_for(self.category))
            else {
                continue;
            };
            let color = color_for(res.color_index);
            let pts: Vec<Point> = points_metrics
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    let x = left_margin + step_x * (i as f32);
                    let val = stats.get(*m);
                    let y = top_margin + plot_h * (1.0 - (val / scale_max) as f32);
                    Point::new(x, y)
                })
                .collect();

            let path = Path::new(|b| {
                if let Some(first) = pts.first() {
                    b.move_to(*first);
                    for p in pts.iter().skip(1) {
                        b.line_to(*p);
                    }
                }
            });
            frame.stroke(&path, Stroke::default().with_color(color).with_width(2.5));

            for (i, p) in pts.iter().enumerate() {
                let circle = Path::circle(*p, 4.5);
                frame.fill(&circle, color);

                let val = stats.get(points_metrics[i]);
                frame.fill_text(Text {
                    content: format!("{val:.2}"),
                    position: Point::new(p.x - 14.0, p.y - 16.0),
                    color,
                    size: 10.5.into(),
                    ..Text::default()
                });
            }
        }
    }

    fn draw_throughput_graph(&self, frame: &mut Frame, bounds: Rectangle) {
        let (text_color, muted_color, grid_color) = self.colors();
        if self.results.is_empty() {
            return;
        }

        let left_margin = 72.0;
        let right_margin = 32.0;
        let top_margin = 36.0;
        let bottom_margin = 52.0;
        let plot_w = (bounds.width - left_margin - right_margin).max(160.0);
        let plot_h = (bounds.height - top_margin - bottom_margin).max(160.0);

        let mut max_rps: f64 = 0.0;
        for res in &self.results {
            max_rps = max_rps
                .max(res.summary.offered_rps)
                .max(res.summary.achieved_rps);
        }
        let scale_max = if max_rps <= 0.0 { 10.0 } else { max_rps * 1.15 };

        frame.fill_text(Text {
            content: "Throughput Comparison (Offered vs Achieved RPS)".to_string(),
            position: Point::new(left_margin, 8.0),
            color: text_color,
            size: 14.0.into(),
            ..Text::default()
        });

        for i in 0..=4 {
            let frac = i as f32 / 4.0;
            let y = top_margin + plot_h * (1.0 - frac);
            let line = Path::line(
                Point::new(left_margin, y),
                Point::new(left_margin + plot_w, y),
            );
            frame.stroke(
                &line,
                Stroke::default().with_color(grid_color).with_width(1.0),
            );
            frame.fill_text(Text {
                content: format!("{:.0} rps", scale_max * (frac as f64)),
                position: Point::new(6.0, y - 7.0),
                color: muted_color,
                size: 11.0.into(),
                ..Text::default()
            });
        }

        let slot_w = plot_w / (self.results.len() as f32);
        let bar_w = (slot_w * 0.30).clamp(14.0, 56.0);

        for (idx, res) in self.results.iter().enumerate() {
            let center_x = left_margin + slot_w * (idx as f32 + 0.5);
            let color = color_for(res.color_index);
            let offered_color = Color { a: 0.32, ..color };

            let offered_h = ((res.summary.offered_rps / scale_max) as f32) * plot_h;
            let achieved_h = ((res.summary.achieved_rps / scale_max) as f32) * plot_h;

            // Offered bar (left)
            frame.fill_rectangle(
                Point::new(center_x - bar_w - 2.0, top_margin + plot_h - offered_h),
                Size::new(bar_w, offered_h.max(2.0)),
                offered_color,
            );
            // Achieved bar (right)
            frame.fill_rectangle(
                Point::new(center_x + 2.0, top_margin + plot_h - achieved_h),
                Size::new(bar_w, achieved_h.max(2.0)),
                color,
            );

            // Value labels
            frame.fill_text(Text {
                content: format!("{:.1}", res.summary.achieved_rps),
                position: Point::new(center_x + 2.0, top_margin + plot_h - achieved_h - 16.0),
                color,
                size: 11.0.into(),
                ..Text::default()
            });

            // Result label on X axis
            let short_label: String = res.label.chars().take(18).collect();
            frame.fill_text(Text {
                content: short_label,
                position: Point::new(center_x - bar_w, top_margin + plot_h + 10.0),
                color: text_color,
                size: 11.5.into(),
                ..Text::default()
            });

            if let Some(fail_rate) = res.summary.unexpected_failure_rate {
                frame.fill_text(Text {
                    content: format!("fail: {:.2}%", fail_rate * 100.0),
                    position: Point::new(center_x - bar_w, top_margin + plot_h + 26.0),
                    color: if fail_rate < 0.001 {
                        Color::from_rgb(0.30, 0.82, 0.50)
                    } else {
                        Color::from_rgb(0.95, 0.42, 0.42)
                    },
                    size: 10.5.into(),
                    ..Text::default()
                });
            }
        }
    }
}

impl canvas::Program<crate::Message> for ComparisonChart {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());

        match self.kind {
            GraphKind::BarChart => self.draw_bar_chart(&mut frame, bounds),
            GraphKind::PercentileCurve => self.draw_percentile_curve(&mut frame, bounds),
            GraphKind::Throughput => self.draw_throughput_graph(&mut frame, bounds),
        }

        vec![frame.into_geometry()]
    }
}

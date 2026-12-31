use std::borrow::Cow;

use cpui::{Color, IconName, Key, Motion, Rect, Sizing, Style, Theme, Ui};
use otter_core::model::Task;

use crate::model::Status;
use crate::settings::{chrome_color, selected_fill};

pub fn divider(ui: &mut Ui<'_>) {
    let t = ui.theme();
    ui.container(Style::default().w_fill().h(1).bg(t.border))
        .children(|_| {});
}

fn header_tabs<T: Copy + PartialEq, L: std::fmt::Display>(
    ui: &mut Ui<'_>,
    current: &mut T,
    tabs: &[(T, L)],
) {
    let t = ui.theme();
    ui.with_theme(
        Theme {
            foreground: t.accent,
            ..t
        },
        |ui| {
            ui.tabs(current, tabs).line();
        },
    );
}

pub fn navigation<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui<'_>,
    current: &mut T,
    items: [(T, IconName, &'static str, Option<usize>); N],
    in_header: bool,
) {
    let t = ui.theme();
    if in_header {
        let tabs = items.map(|(value, _, label, badge)| {
            let text = match badge {
                Some(count) => Cow::Owned(format!("{label} · {count}")),
                None => Cow::Borrowed(label),
            };
            (value, text)
        });
        header_tabs(ui, current, &tabs);
        return;
    }
    ui.column().w_fill().gap(3).children(|ui| {
        for (value, icon, label, badge) in items {
            let item_theme = Theme {
                muted: chrome_color(&t).mix(t.accent, selected_fill(&t).a),
                foreground: if *current == value {
                    t.accent
                } else {
                    t.foreground
                },
                ..t
            };
            ui.with_theme(item_theme, |ui| {
                let item = ui.sidebar_item(current, value, label).icon(icon);
                if let Some(count) = badge {
                    item.badge(count).response();
                }
            });
        }
    });
}

pub fn icon_tile(ui: &mut Ui<'_>, icon: IconName, color: Color, side: f32) -> cpui::Response {
    ui.container(
        Style::row()
            .w(side)
            .h(side)
            .items_center()
            .justify_center()
            .rounded((side * 0.28).min(10.0))
            .bg(color.alpha(0.12)),
    )
    .children_with_response(|ui| {
        ui.icon(icon).size(side * 0.55).text_color(color);
    })
    .1
}

pub fn ghost_icon(ui: &mut Ui<'_>, icon: IconName, tip: &str) -> bool {
    ui.button(tip)
        .small()
        .icon(icon)
        .ghost()
        .icon_only()
        .tooltip(tip)
        .clicked()
}

/// 带点击旋转动画的刷新图标按钮；返回是否被鼠标或键盘激活。
///
/// 每次激活让图标顺时针转一圈，动画进度由 CPUI 跨帧保存；关闭界面动效时直接跳到终点。
pub fn refresh_icon(ui: &mut Ui<'_>, tip: &str) -> bool {
    let t = ui.theme();
    let height = t.control_height_sm;
    let color = t.foreground;
    let icon_side = t.font_size_sm + 2.0;
    let hover_bg = t.muted;
    let active_bg = t.muted.mix(t.foreground, 0.06);
    let mut turns = ui.local("refresh-spin-turns", || 0_u32);
    let progress = ui.animate_with(
        "refresh-spin",
        turns as f32,
        Motion::new(0.45).cubic_bezier(0.2, 0.0, 0.0, 1.0),
    );
    // 整圈结束时浮点误差可能让 fract 贴近 1，直接归零避免停在歪斜的末帧。
    let mut phase = progress - progress.floor();
    if phase > 0.999 {
        phase = 0.0;
    }
    let angle = phase * std::f32::consts::TAU;
    let style = Style::row()
        .w(height)
        .h(height)
        .rounded(t.radius)
        .bg(t.muted.alpha(0.0))
        .center();
    let response = ui
        .container(style)
        .hover(move |s| s.bg(hover_bg))
        .active(move |s| s.bg(active_bg))
        .children_with_response(|ui| {
            ui.canvas(height, height)
                .keys(&[Key::Enter, Key::Space])
                .aria_role(cpui::accesskit::Role::Button)
                .aria_label(tip)
                .rounded(t.radius)
                .paint(move |p| paint_refresh_icon(p, angle, icon_side, color))
        })
        .0;
    let activated = response.clicked()
        || ui.key_pressed_on(&response, Key::Enter)
        || ui.key_pressed_on(&response, Key::Space);
    if activated {
        turns = turns.wrapping_add(1);
        ui.request_repaint();
    }
    ui.local_mut("refresh-spin-turns", || 0_u32, |saved| *saved = turns);
    ui.tooltip(&response, tip);
    activated
}

/// 按 24 格刷新图标的线段绘制缩小并绕中心旋转后的图标。
fn paint_refresh_icon(p: &mut cpui::Painter<'_>, angle: f32, side: f32, color: Color) {
    let (w, h) = p.size();
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let scale = side / 24.0;
    let stroke = (2.0 * scale).max(1.0);
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (sin, cos) = angle.sin_cos();
    let point = |x: f32, y: f32| -> (f32, f32) {
        let dx = (x - 12.0) * scale;
        let dy = (y - 12.0) * scale;
        (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos)
    };
    const STEPS: usize = 48;
    let end = 315.0_f32.to_radians();
    let mut prev = point(12.0 + 8.0, 12.0);
    for step in 1..=STEPS {
        let a = end * step as f32 / STEPS as f32;
        let next = point(12.0 + 8.0 * a.cos(), 12.0 + 8.0 * a.sin());
        p.line(prev, next, stroke, color);
        prev = next;
    }
    for ((fx, fy), (tx, ty)) in [
        ((17.657, 6.343), (20.0, 8.4)),
        ((20.0, 8.4), (20.0, 4.036)),
        ((20.0, 8.4), (15.636, 8.4)),
    ] {
        p.line(point(fx, fy), point(tx, ty), stroke, color);
    }
}

pub fn primary_icon(ui: &mut Ui<'_>, icon: IconName, tip: &str) -> bool {
    ui.button(tip)
        .small()
        .icon(icon)
        .primary()
        .icon_only()
        .tooltip(tip)
        .clicked()
}

pub fn mini_progress(ui: &mut Ui<'_>, fraction: f32, color: Color, width: f32) {
    let f = fraction.clamp(0.0, 1.0);
    ui.canvas(width, 5.0).paint(move |p| {
        let (w, h) = p.size();
        let track = p.theme().border;
        let y = (h - 5.0) / 2.0;
        p.rounded(Rect::new(0.0, y, w, 5.0), 2.5, track);
        let fw = w * f;
        if fw > 0.5 {
            p.rounded(Rect::new(0.0, y, fw, 5.0), (fw / 2.0).min(2.5), color);
        }
    });
}

/// 每个子任务一段的分段进度条。
///
/// 完成=成功色、执行中=强调色（按进度填充）、失败=危险色、暂停=警告色、等待=边框色。
/// 一眼能看出「卡在哪一个文件」，比一条总进度条更有信息量。
pub fn segmented_progress(ui: &mut Ui<'_>, task: &Task, height: f32) {
    let segments: Vec<(f32, Status)> = task
        .subtasks
        .iter()
        .map(|sub| (sub.fraction(), sub.status))
        .collect();
    if segments.is_empty() {
        ui.progress(f64::from(task.progress())).w_fill();
        return;
    }
    ui.canvas(Sizing::FILL, height).paint(move |p| {
        let (width, height) = p.size();
        // 先把颜色取出来：p.theme() 借用 p，之后还要用 p 画图。
        let (done, running, failed, paused, queued, track) = {
            let t = p.theme();
            (
                t.success,
                t.accent,
                t.danger,
                t.warning,
                t.muted_foreground,
                t.border,
            )
        };
        let count = segments.len() as f32;
        let gap = (width / count / 3.0).min(3.0);
        let segment = (width - gap * (count - 1.0)) / count;
        let radius = segment.min(height) / 2.0;
        for (index, (fraction, status)) in segments.iter().enumerate() {
            let x = index as f32 * (segment + gap);
            let color = match status {
                Status::Done => done,
                Status::Running => running,
                Status::Failed => failed,
                Status::Paused => paused,
                Status::Queued | Status::Skipped | Status::Cancelled => queued,
            };
            p.rounded(Rect::new(x, 0.0, segment, height), radius, track);
            let filled = segment * fraction.clamp(0.0, 1.0);
            if filled > 0.0 {
                p.rounded(
                    Rect::new(x, 0.0, filled, height),
                    radius.min(filled / 2.0),
                    color,
                );
            }
        }
    });
}

pub fn section_label(ui: &mut Ui<'_>, title: &str) {
    ui.text(title)
        .text_sm()
        .font_semibold()
        .muted()
        .letter_spacing(0.4);
}

pub fn search_input<'u, 'a>(ui: &'u mut Ui<'a>, value: &'u mut String, placeholder: &str) -> bool {
    ui.text_input(value)
        .placeholder(placeholder)
        .icon(IconName::Search)
        .clearable()
        .small()
        .w_fill()
        .response()
        .changed()
}

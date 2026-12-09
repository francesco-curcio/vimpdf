//! The Print window (`:print`, `<D-p>` / `<C-p>`): printer, pages, copies,
//! two-sided, fit to page. Driven by keys (j k pick a row, h l change it,
//! page numbers are typed straight in, Enter prints, Esc cancels) or the
//! mouse.

use eframe::egui::{self, Align2, Grid, RichText, Vec2};

use super::BAR_DIM;
use crate::print::{Job, MAX_COPIES};

const ROWS: usize = 5;
const PAGES: usize = 1;
const COPIES: usize = 2;

pub enum Outcome {
    Print(Job),
    Cancel,
}

pub struct PrintWindow {
    pub job: Job,
    /// `None` first: the system default.
    choices: Vec<Option<String>>,
    default: Option<String>,
    row: usize,
}

impl PrintWindow {
    pub fn new(job: Job, printers: Vec<String>, default: Option<String>) -> Self {
        let mut choices = vec![None];
        choices.extend(printers.into_iter().map(Some));
        PrintWindow {
            job,
            choices,
            default,
            row: 0,
        }
    }

    fn label(&self, p: &Option<String>) -> String {
        match (p, &self.default) {
            (Some(p), _) => p.clone(),
            (None, Some(d)) => format!("Default ({d})"),
            (None, None) => "Default".into(),
        }
    }

    /// Step the current row's value: back (`-1`) or forward (`1`).
    fn change(&mut self, step: i64) {
        let job = &mut self.job;
        match self.row {
            0 => {
                let n = self.choices.len() as i64;
                let at = self
                    .choices
                    .iter()
                    .position(|c| *c == job.printer)
                    .unwrap_or(0) as i64;
                job.printer = self.choices[(at + step).rem_euclid(n) as usize].clone();
            }
            COPIES => {
                job.copies = (i64::from(job.copies) + step).clamp(1, i64::from(MAX_COPIES)) as u32;
            }
            3 => job.two_sided = !job.two_sided,
            4 => job.fit = !job.fit,
            _ => {}
        }
    }

    /// A key; every key is taken while the window is open.
    pub fn key(&mut self, tok: &str) -> Option<Outcome> {
        if self.row == PAGES {
            match tok {
                c if c.len() == 1 && crate::print::is_page_char(c) => {
                    self.job.pages.push_str(c);
                    return None;
                }
                "<BS>" => {
                    self.job.pages.pop();
                    return None;
                }
                "a" => {
                    self.job.pages.clear();
                    return None;
                }
                _ => {}
            }
        }
        match tok {
            "j" | "<Down>" | "<Tab>" | "<C-n>" => self.row = (self.row + 1).min(ROWS - 1),
            "k" | "<Up>" | "<S-Tab>" | "<C-p>" => self.row = self.row.saturating_sub(1),
            "h" | "<Left>" | "-" => self.change(-1),
            "l" | "<Right>" | "+" | "<Space>" => self.change(1),
            "<CR>" => return Some(Outcome::Print(self.job.clone())),
            "<Esc>" | "q" => return Some(Outcome::Cancel),
            _ => {}
        }
        None
    }

    /// Draw the window; `pages` says how many pages and which one is shown.
    pub fn show(&mut self, ctx: &egui::Context, font_size: f32, pages: &str) -> Option<Outcome> {
        let mut outcome = None;
        let mut open = true;
        egui::Window::new("Print")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.style_mut().override_font_id =
                    Some(egui::FontId::proportional(font_size.min(18.0)));
                Grid::new("vimpdf-print")
                    .num_columns(2)
                    .spacing([16.0, 8.0])
                    .show(ui, |ui| {
                        for row in 0..ROWS {
                            let name =
                                ["Printer", "Pages", "Copies", "Two-sided", "Fit to page"][row];
                            if ui.selectable_label(self.row == row, name).clicked() {
                                self.row = row;
                            }
                            self.control(ui, row, pages);
                            ui.end_row();
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Print").clicked() {
                        outcome = Some(Outcome::Print(self.job.clone()));
                    }
                    if ui.button("Cancel").clicked() {
                        outcome = Some(Outcome::Cancel);
                    }
                });
                ui.label(
                    RichText::new(
                        "j k pick · h l change · type pages, a = all · Enter prints · Esc cancels",
                    )
                    .color(BAR_DIM)
                    .small(),
                );
            });
        if !open {
            outcome = Some(Outcome::Cancel);
        }
        outcome
    }

    fn control(&mut self, ui: &mut egui::Ui, row: usize, pages: &str) {
        match row {
            0 => {
                let current = self.label(&self.job.printer);
                let mut picked = None;
                egui::ComboBox::from_id_salt("vimpdf-printer")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for c in &self.choices {
                            if ui
                                .selectable_label(*c == self.job.printer, self.label(c))
                                .clicked()
                            {
                                picked = Some(c.clone());
                            }
                        }
                    });
                if let Some(p) = picked {
                    self.job.printer = p;
                }
            }
            PAGES => {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.job.pages)
                            .hint_text("all")
                            .desired_width(120.0),
                    );
                    ui.label(RichText::new(pages).color(BAR_DIM).small());
                });
            }
            COPIES => {
                ui.add(egui::DragValue::new(&mut self.job.copies).range(1..=MAX_COPIES));
            }
            3 => {
                ui.checkbox(&mut self.job.two_sided, "");
            }
            _ => {
                ui.checkbox(&mut self.job.fit, "");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_without_choosing_anything() {
        let ctx = egui::Context::default();
        let mut w = PrintWindow::new(Job::default(), vec!["A".into()], Some("A".into()));
        for _ in 0..2 {
            let mut outcome = None;
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                outcome = w.show(ctx, 14.0, "of 3");
            })
            .textures_delta
            .clear();
            assert!(outcome.is_none());
        }
    }

    #[test]
    fn keys_fill_in_the_job() {
        let mut w = PrintWindow::new(Job::default(), vec!["A".into(), "B".into()], None);
        w.key("l");
        assert_eq!(w.job.printer.as_deref(), Some("A"));
        w.key("h");
        w.key("h");
        assert_eq!(w.job.printer.as_deref(), Some("B"), "wraps around");
        w.key("j");
        for tok in ["1", "-", "3", ",", "%", "<BS>"] {
            w.key(tok);
        }
        assert_eq!(w.job.pages, "1-3,");
        w.key("j");
        w.key("l");
        w.key("l");
        w.key("-");
        assert_eq!(w.job.copies, 2);
        w.key("j");
        w.key("<Space>");
        w.key("j");
        w.key("j");
        w.key("l");
        assert!(w.job.two_sided && w.job.fit);
        assert!(matches!(w.key("<CR>"), Some(Outcome::Print(j)) if j.copies == 2));
        assert!(matches!(w.key("<Esc>"), Some(Outcome::Cancel)));
    }
}

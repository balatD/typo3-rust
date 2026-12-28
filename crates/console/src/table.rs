//! `Table` in its default style. Cells that span rows, other styles, titles and other orientations are
//! not ported.

use std::collections::HashMap;

use crate::formatter::{Color, escape_trailing_backslash, tags};
use crate::{Output, Result, escape, width};

/// The columns around the content of a cell (`" %s "`).
const PADDING: usize = 2;
const SEPARATOR: usize = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    text: String,
    colspan: usize,
    is_separator: bool,
}

impl Cell {
    /// `new TableCell($text, ['colspan' => $colspan])`.
    pub fn spanning(text: &str, colspan: usize) -> Self {
        Self {
            text: text.into(),
            colspan,
            is_separator: false,
        }
    }

    /// `new TableSeparator(['colspan' => $colspan])` in a row.
    pub fn separator(colspan: usize) -> Self {
        Self {
            is_separator: true,
            ..Self::spanning("", colspan)
        }
    }
}

impl<T: Into<String>> From<T> for Cell {
    fn from(text: T) -> Self {
        Self::spanning(&text.into(), 1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Cells(Vec<Cell>),
    /// `new TableSeparator()`
    Separator,
}

impl<T: Into<Cell>, const N: usize> From<[T; N]> for Row {
    fn from(cells: [T; N]) -> Self {
        Self::Cells(cells.into_iter().map(Into::into).collect())
    }
}

#[derive(Default)]
pub struct Table {
    pub headers: Vec<Cell>,
    pub rows: Vec<Row>,
    /// `setColumnMaxWidth()`.
    pub max_widths: HashMap<usize, usize>,
    /// The widths spanning cells have set, also for the next time.
    widths: HashMap<usize, usize>,
}

/// Lines of the output, one or more for each row; `None` for the end of the header.
enum Group {
    Divider,
    Separator,
    Lines(Vec<Vec<Cell>>),
}

impl Table {
    pub fn new(headers: impl IntoIterator<Item = impl Into<Cell>>) -> Self {
        Self {
            headers: headers.into_iter().map(Into::into).collect(),
            ..Self::default()
        }
    }

    pub fn render(&mut self, output: &Output) -> Result<()> {
        let mut rows = vec![Row::Cells(self.headers.clone()), Row::Separator];
        rows.extend(self.rows.iter().cloned());
        let mut columns = 0;
        for row in &mut rows {
            if let Row::Cells(cells) = row {
                for cell in cells.iter_mut() {
                    cell.text = close_styles(&cell.text, None)?;
                }
                columns = columns.max(cells.iter().map(|cell| cell.colspan).sum());
            }
        }
        let mut groups = Vec::new();
        for (index, row) in rows.into_iter().enumerate() {
            groups.push(match row {
                Row::Separator if index == 1 => Group::Divider,
                Row::Separator => Group::Separator,
                Row::Cells(cells) => Group::Lines(self.lines(cells, output)?),
            });
        }
        let widths = self.column_widths(&groups, columns, output)?;
        let page = Page { output, widths };
        let mut is_header = true;
        let mut is_first = false;
        let mut separators = 0;
        let mut previous: Option<Vec<Cell>> = None;
        for group in groups {
            let lines = match group {
                Group::Divider => {
                    is_header = false;
                    is_first = true;
                    continue;
                }
                Group::Separator => {
                    separators += 1;
                    continue;
                }
                Group::Lines(lines) => lines,
            };
            let mut has_top = false;
            for line in lines {
                if line.is_empty() {
                    continue;
                }
                for _ in 0..std::mem::take(&mut separators) {
                    page.separator(previous.as_deref(), Some(&line), true, true)?;
                }
                if is_header && !has_top {
                    page.separator(None, Some(&line), false, true)?;
                    has_top = true;
                }
                if std::mem::take(&mut is_first) {
                    let has_header = !self.headers.is_empty();
                    page.separator(previous.as_deref(), Some(&line), has_header, true)?;
                }
                page.row(&line, is_header)?;
                previous = Some(line);
            }
        }
        for _ in 0..separators {
            page.separator(previous.as_deref(), None, true, true)?;
        }
        page.separator(previous.as_deref(), None, true, false)
    }

    /// `buildTableRows()` for one row: the lines of its cells, wrapped at the maximal widths.
    fn lines(&mut self, cells: Vec<Cell>, output: &Output) -> Result<Vec<Vec<Cell>>> {
        let formatter = output.formatter();
        let border = SEPARATOR + PADDING;
        let mut lines: Vec<Vec<Cell>> = vec![cells.clone()];
        let mut first = 0;
        for (position, cell) in cells.iter().enumerate() {
            let covered = first..first + cell.colspan;
            first += cell.colspan;
            let limited: Vec<(usize, bool)> = covered
                .clone()
                .filter_map(|column| {
                    if self.max_widths.contains_key(&column) {
                        return Some((column, true));
                    }
                    let has_width = self.widths.get(&column).is_some_and(|width| *width > 0);
                    (has_width && cell.colspan > 1).then_some((column, false))
                })
                .collect();
            let width_of = |(column, is_max): &(usize, bool)| match is_max {
                true => self.max_widths[column],
                false => self.widths[column],
            };
            let mut limit: usize = limited.iter().map(width_of).sum();
            if limited.len() == 1 && cell.colspan > 1 {
                limit *= cell.colspan;
            } else if limited.len() > 1 {
                limit += (limited.len() - 1) * border;
            }
            let columns = formatter.width(&cell.text)?;
            let is_wrapped = limit > 0 && columns > limit;
            if cell.colspan > 1 && limit > 0 {
                let mut rest = columns.min(limit) as i64;
                let mut done = Vec::new();
                for (column, is_max) in &limited {
                    let max = *is_max && rest >= self.max_widths[column] as i64;
                    if max {
                        self.widths.insert(*column, self.max_widths[column]);
                        done.push(*column);
                        rest -= (self.max_widths[column] + border) as i64;
                    }
                }
                for column in covered.filter(|column| !done.contains(column)) {
                    let width = usize::try_from(rest + border as i64).unwrap_or(0);
                    self.widths.insert(column, width);
                }
            }
            if !is_wrapped && !cell.text.contains('\n') {
                continue;
            }
            let text = match is_wrapped {
                // Already formatted, and formatted again when it is written
                true => {
                    let wrapped = formatter.format_and_wrap(&cell.text, limit)?;
                    wrapped.replace('<', "\\<").replace('>', "\\>")
                }
                false => close_styles(&cell.text.replace("\r\n", "\n"), Some("\n"))?,
            };
            let parts: Vec<String> = text
                .split('\n')
                .map(|line| escape_trailing_backslash(line.trim_end_matches('\r')))
                .collect();
            for (index, part) in parts.iter().enumerate() {
                let reset = "<fg=default;bg=default></>";
                let end = if index + 1 < parts.len() { reset } else { "" };
                if index == lines.len() {
                    let empty = cells.iter().map(|cell| Cell::spanning("", cell.colspan));
                    lines.push(empty.collect());
                }
                lines[index][position] = Cell::spanning(&format!("{part}{end}"), cell.colspan);
            }
        }
        // `fillCells()`: a cell for each column
        let filled = lines.into_iter().map(|line| {
            let fill = |cell: Cell| {
                let empty = vec![Cell::from(""); cell.colspan - 1];
                std::iter::once(cell).chain(empty)
            };
            line.into_iter().flat_map(fill).collect()
        });
        Ok(filled.collect())
    }

    fn column_widths(&self, groups: &[Group], count: usize, output: &Output) -> Result<Vec<usize>> {
        let formatter = output.formatter();
        let mut widths = vec![0; count];
        for group in groups {
            let Group::Lines(lines) = group else {
                continue;
            };
            for line in lines {
                let mut texts: Vec<String> = line.iter().map(|cell| cell.text.clone()).collect();
                for (index, cell) in line.iter().enumerate() {
                    let text = formatter.plain(&cell.text)?;
                    let columns = width(&text);
                    // The content of a cell over several columns counts in equal parts
                    if cell.colspan > 1 && columns > 0 {
                        let chars: Vec<char> = text.chars().collect();
                        let parts = chars.chunks(columns.div_ceil(cell.colspan));
                        for (position, part) in parts.enumerate() {
                            let part = escape(&part.iter().collect::<String>());
                            match texts.get_mut(index + position) {
                                Some(text) => *text = part,
                                None => texts.push(part),
                            }
                        }
                    }
                }
                for (column, widest) in widths.iter_mut().enumerate() {
                    let text = texts.get(column).map(|text| formatter.width(text));
                    let own = self.widths.get(&column).copied().unwrap_or(0);
                    let mut columns = text.transpose()?.unwrap_or(0).max(own);
                    if let Some(max) = self.max_widths.get(&column) {
                        columns = columns.min(*max);
                    }
                    *widest = (*widest).max(columns);
                }
            }
        }
        Ok(widths.into_iter().map(|width| width + PADDING).collect())
    }
}

struct Page<'o> {
    output: &'o Output,
    widths: Vec<usize>,
}

/// The columns of a line where a cell begins.
fn starts(line: &[Cell], count: usize) -> Vec<bool> {
    let mut starts = vec![true; count];
    for (index, cell) in line.iter().enumerate() {
        let covered = index + 1..(index + cell.colspan).min(count);
        starts[covered].fill(false);
    }
    starts
}

impl Page<'_> {
    fn separator(
        &self,
        above: Option<&[Cell]>,
        below: Option<&[Cell]>,
        has_above: bool,
        has_below: bool,
    ) -> Result<()> {
        let count = self.widths.len();
        if count == 0 {
            return Ok(());
        }
        let above = above.map(|line| starts(line, count));
        let below = below.map(|line| starts(line, count));
        let has_border = |line: &Option<Vec<bool>>, column: usize| {
            line.as_ref().is_none_or(|starts| starts[column])
        };
        let mut markup = String::from("+");
        for (column, width) in self.widths.iter().enumerate() {
            markup += &"-".repeat(*width);
            let is_crossing = column + 1 == count
                || has_above && has_border(&above, column + 1)
                || has_below && has_border(&below, column + 1);
            markup.push(if is_crossing { '+' } else { '-' });
        }
        self.output.writeln(&markup)
    }

    fn row(&self, line: &[Cell], is_header: bool) -> Result<()> {
        let mut content = String::from("|");
        let starts = starts(line, self.widths.len());
        for (column, _) in starts.iter().enumerate().filter(|(_, starts)| **starts) {
            content += &self.cell(line.get(column), column, is_header)?;
            content.push('|');
        }
        self.output.writeln(&content)
    }

    fn cell(&self, cell: Option<&Cell>, column: usize, is_header: bool) -> Result<String> {
        let empty = Cell::from("");
        let cell = cell.unwrap_or(&empty);
        let covered = self.widths.iter().skip(column).take(cell.colspan);
        let columns = covered.sum::<usize>() + (cell.colspan - 1) * SEPARATOR;
        if cell.is_separator {
            return Ok("-".repeat(columns));
        }
        let missing = columns.saturating_sub(self.output.formatter().width(&cell.text)? + PADDING);
        let text = format!(" {} {}", cell.text, " ".repeat(missing));
        let text = escape_trailing_backslash(&text);
        Ok(match is_header {
            true => format!("<info>{text}</info>"),
            false => text,
        })
    }
}

/// `closeStyles()`: a cell closes the tags it opens, with a line break each of its lines.
fn close_styles(text: &str, line_break: Option<&str>) -> Result<String> {
    if !text.contains('<') || line_break.is_some_and(|eol| !text.contains(eol)) {
        return Ok(text.to_string());
    }
    struct Open {
        tag: String,
        style: Color,
        close: String,
    }
    let lines: Vec<&str> = match line_break {
        Some(eol) => text.split(eol).collect(),
        None => vec![text],
    };
    let mut open: Vec<Open> = Vec::new();
    let mut closed = Vec::new();
    let mut has_open = false;
    for (index, line) in lines.iter().enumerate() {
        let before: String = open.iter().map(|one| one.tag.as_str()).collect();
        for tag in tags(line)? {
            if !tag.is_open && tag.content.is_empty() {
                open.pop();
                continue;
            }
            let Some(style) = Color::of_tag(tag.content)? else {
                continue;
            };
            if tag.is_open {
                let content = tag.content;
                open.push(Open {
                    tag: tag.text.to_string(),
                    style,
                    close: match content.contains(['<', '>']) {
                        true => "</>".into(),
                        false => format!("</{content}>"),
                    },
                });
            } else if let Some(index) = open.iter().rposition(|one| one.style == style) {
                open.truncate(index);
            }
        }
        if line_break.is_none() || index + 1 < lines.len() {
            has_open |= !open.is_empty();
        }
        let content = line.trim_end_matches('\\');
        let after: String = open.iter().rev().map(|one| one.close.as_str()).collect();
        closed.push(format!(
            "{before}{content}{after}{}",
            &line[content.len()..]
        ));
    }
    Ok(match has_open {
        true => closed.join(line_break.unwrap_or_default()),
        false => text.to_string(),
    })
}

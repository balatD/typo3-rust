//! `Pagination\QueryResultPaginator` with the paginations of `core/Classes/Pagination`. Templates
//! read both through their getters.

use std::rc::Rc;

use typo3_php::{Array, Object, Value};

use crate::persistence::QueryResult;
use crate::{Error, Result};

const NAMESPACE: &str = "TYPO3\\CMS\\Core\\Pagination\\";

/// `ArrayPaginator` and `QueryResultPaginator`: one page of a list.
#[derive(Debug, Clone)]
pub struct Paginator {
    class: &'static str,
    items: Value,
    items_on_page: usize,
    total: usize,
    current_page: i64,
    number_of_pages: i64,
    items_per_page: i64,
}

fn check(name: &str, code: i64, value: i64) -> Result<i64> {
    if value < 1 {
        return Err(Error::new(
            "InvalidArgumentException",
            code,
            format!("Argument ${name} must be greater than 0"),
        ));
    }
    Ok(value)
}

impl Paginator {
    /// `updateInternalState()`; `items` returns the items for a limit and offset with their
    /// number.
    fn new(
        class: &'static str,
        total: usize,
        current_page: i64,
        items_per_page: i64,
        items: impl FnOnce(i64, i64) -> Result<(Value, usize)>,
    ) -> Result<Self> {
        let current_page = check("currentPageNumber", 1573047338, current_page)?;
        let items_per_page = check("itemsPerPage", 1573061766, items_per_page)?;
        let number_of_pages = (total as i64 + items_per_page - 1)
            .div_euclid(items_per_page)
            .max(1);
        let current_page = current_page.min(number_of_pages);
        let (items, items_on_page) = items(items_per_page, items_per_page * (current_page - 1))?;
        Ok(Self {
            class,
            items,
            items_on_page,
            total,
            current_page,
            number_of_pages,
            items_per_page,
        })
    }

    /// `new ArrayPaginator()`.
    pub fn of_array(items: &Array, current_page: i64, items_per_page: i64) -> Result<Self> {
        Self::new(
            "TYPO3\\CMS\\Core\\Pagination\\ArrayPaginator",
            items.len(),
            current_page,
            items_per_page,
            |limit, offset| {
                // array_slice(): integer keys are renumbered
                let mut page = Array::new();
                let entries = items.iter().skip(offset as usize).take(limit as usize);
                for (key, value) in entries {
                    match key {
                        typo3_php::Key::Int(_) => page.push(value.clone()),
                        key => page.insert(key.clone(), value.clone()),
                    }
                }
                let count = page.len();
                Ok((page.into(), count))
            },
        )
    }

    /// `new QueryResultPaginator()`.
    pub fn of_query_result(
        result: &QueryResult,
        current_page: i64,
        items_per_page: i64,
    ) -> Result<Self> {
        Self::new(
            "TYPO3\\CMS\\Extbase\\Pagination\\QueryResultPaginator",
            result.len()?,
            current_page,
            items_per_page,
            |limit, offset| {
                let query = result.query().clone();
                let page = query.set_limit(limit)?.set_offset(offset)?.execute()?;
                Ok((page.to_value()?, page.len()?))
            },
        )
    }

    /// `getPaginatedItems()`.
    pub fn paginated_items(&self) -> &Value {
        &self.items
    }

    pub fn current_page_number(&self) -> i64 {
        self.current_page
    }

    pub fn number_of_pages(&self) -> i64 {
        self.number_of_pages
    }

    pub fn total_number_of_items(&self) -> usize {
        self.total
    }

    pub fn number_of_items_on_current_page(&self) -> usize {
        self.items_on_page
    }

    /// `getKeyOfFirstPaginatedItem()`.
    pub fn key_of_first_paginated_item(&self) -> i64 {
        if self.items_on_page == 0 {
            return 0;
        }
        self.items_per_page * (self.current_page - 1)
    }

    /// `getKeyOfLastPaginatedItem()`.
    pub fn key_of_last_paginated_item(&self) -> i64 {
        if self.items_on_page == 0 {
            return 0;
        }
        (self.items_per_page * self.current_page).min(self.total as i64) - 1
    }
}

impl Object for Paginator {
    fn class_name(&self) -> &str {
        self.class
    }

    fn has_method(&self, name: &str) -> bool {
        getter(PAGINATOR_GETTERS, name).is_some()
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        Ok(match getter(PAGINATOR_GETTERS, name) {
            Some("getPaginatedItems") => self.items.clone(),
            Some("getNumberOfPages") => self.number_of_pages.into(),
            Some("getCurrentPageNumber") => self.current_page.into(),
            Some("getKeyOfFirstPaginatedItem") => self.key_of_first_paginated_item().into(),
            Some("getKeyOfLastPaginatedItem") => self.key_of_last_paginated_item().into(),
            Some("getTotalNumberOfItems") => (self.total as i64).into(),
            Some("getNumberOfItemsOnCurrentPage") => (self.items_on_page as i64).into(),
            _ => return Err(unknown_method(self.class, name)),
        })
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class)
            || is_class(class, "AbstractPaginator")
            || is_class(class, "PaginatorInterface")
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

const PAGINATOR_GETTERS: &[&str] = &[
    "getPaginatedItems",
    "getNumberOfPages",
    "getCurrentPageNumber",
    "getKeyOfFirstPaginatedItem",
    "getKeyOfLastPaginatedItem",
    "getTotalNumberOfItems",
    "getNumberOfItemsOnCurrentPage",
];

fn getter(getters: &[&'static str], name: &str) -> Option<&'static str> {
    getters
        .iter()
        .copied()
        .find(|getter| getter.eq_ignore_ascii_case(name))
}

fn is_class(class: &str, name: &str) -> bool {
    class
        .trim_start_matches('\\')
        .eq_ignore_ascii_case(&format!("{NAMESPACE}{name}"))
}

fn unknown_method(class: &str, name: &str) -> typo3_php::Error {
    typo3_php::Error::new(
        typo3_php::Error::ERROR,
        format!("Call to undefined method {class}::{name}()"),
    )
}

/// `SimplePagination`, or `SlidingWindowPagination` with a display range.
#[derive(Debug, Clone)]
pub struct Pagination {
    paginator: Rc<Paginator>,
    window: Option<Window>,
}

#[derive(Debug, Clone, Copy)]
struct Window {
    start: i64,
    end: i64,
    maximum_number_of_links: i64,
}

impl Pagination {
    /// `new SimplePagination()`.
    pub fn simple(paginator: Paginator) -> Self {
        Self {
            paginator: Rc::new(paginator),
            window: None,
        }
    }

    /// `new SlidingWindowPagination()`.
    pub fn sliding_window(paginator: Paginator, maximum_number_of_links: i64) -> Self {
        let maximum_number_of_links = match maximum_number_of_links {
            links if links > 0 => links,
            _ => 10,
        };
        let pages = paginator.number_of_pages;
        let links = maximum_number_of_links.min(pages);
        let delta = links / 2;
        let mut start = paginator.current_page - delta;
        let mut end = paginator.current_page + delta - i64::from(links % 2 == 0);
        if start < 1 {
            end -= start - 1;
        }
        if end > pages {
            start -= end - pages;
        }
        Self {
            paginator: Rc::new(paginator),
            window: Some(Window {
                start: start.max(1),
                end: end.min(pages),
                maximum_number_of_links,
            }),
        }
    }

    pub fn paginator(&self) -> &Paginator {
        &self.paginator
    }

    fn page_number(&self, offset: i64) -> Value {
        let page = self.paginator.current_page + offset;
        if (1..=self.paginator.number_of_pages).contains(&page) {
            page.into()
        } else {
            Value::Null
        }
    }

    fn class(&self) -> &'static str {
        if self.window.is_some() {
            "TYPO3\\CMS\\Core\\Pagination\\SlidingWindowPagination"
        } else {
            "TYPO3\\CMS\\Core\\Pagination\\SimplePagination"
        }
    }
}

const PAGINATION_GETTERS: &[&str] = &[
    "getPreviousPageNumber",
    "getNextPageNumber",
    "getFirstPageNumber",
    "getLastPageNumber",
    "getStartRecordNumber",
    "getEndRecordNumber",
    "getAllPageNumbers",
    "getPaginator",
];

const WINDOW_GETTERS: &[&str] = &[
    "getDisplayRangeStart",
    "getDisplayRangeEnd",
    "getHasLessPages",
    "getHasMorePages",
    "getMaximumNumberOfLinks",
];

impl Object for Pagination {
    fn class_name(&self) -> &str {
        self.class()
    }

    fn has_method(&self, name: &str) -> bool {
        getter(PAGINATION_GETTERS, name).is_some()
            || self.window.is_some() && getter(WINDOW_GETTERS, name).is_some()
    }

    fn call_method(&self, name: &str, _: Vec<Value>) -> Result<Value, typo3_php::Error> {
        let pages = self.paginator.number_of_pages;
        if let (Some(window), Some(name)) = (self.window, getter(WINDOW_GETTERS, name)) {
            return Ok(match name {
                "getDisplayRangeStart" => window.start.into(),
                "getDisplayRangeEnd" => window.end.into(),
                "getHasLessPages" => (window.start > 2).into(),
                "getHasMorePages" => (window.end + 1 < pages).into(),
                _ => window.maximum_number_of_links.into(),
            });
        }
        Ok(match getter(PAGINATION_GETTERS, name) {
            Some("getPreviousPageNumber") => self.page_number(-1),
            Some("getNextPageNumber") => self.page_number(1),
            Some("getFirstPageNumber") => 1.into(),
            Some("getLastPageNumber") => pages.into(),
            Some("getStartRecordNumber") => {
                (self.paginator.key_of_first_paginated_item() + 1).into()
            }
            Some("getEndRecordNumber") => (self.paginator.key_of_last_paginated_item() + 1).into(),
            Some("getAllPageNumbers") => {
                let (start, end) = self.window.map_or((1, pages), |w| (w.start, w.end));
                (start..=end).collect::<Array>().into()
            }
            Some("getPaginator") => Value::Object(self.paginator.clone()),
            _ => return Err(unknown_method(self.class(), name)),
        })
    }

    fn instance_of(&self, class: &str) -> bool {
        class.eq_ignore_ascii_case(self.class()) || is_class(class, "PaginationInterface")
    }
}

//! `PrepareTypoScriptFrontendRendering`: page information, TypoScript, the page of the cache
//! or the page renderer language for a page to generate.

use std::rc::Rc;

use typo3_typoscript::include_tree::SysTemplateRow;
use typo3_typoscript::{FrontendTypoScript, FrontendTypoScriptFactory, sys_template_repository};

use crate::application::Next;
use crate::error_controller::{self, reasons};
use crate::event::{ShouldUseCachedPageDataIfAvailableEvent, listener_error};
use crate::http::Response;
use crate::page_information::{self, Failure};
use crate::pipeline::{FrontendRequest, PageInformation, Scope};
use crate::{Error, conditions, page_cache};

pub(super) fn prepare_typoscript_frontend_rendering<'a>(
    scope: &Scope<'a>,
    mut request: FrontendRequest<'a>,
    next: Next<'_, 'a>,
) -> Result<Response, Error> {
    let instance = scope.instance;
    let (Some(arguments), Some(_)) = (&request.page_arguments, &request.normalized_params) else {
        return Err(Error::exception(
            1703150865,
            "Request attribute \"routing\" or \"normalizedParams\" not found. Error in previous middleware.",
        ));
    };
    let page_type = arguments.page_type().to_string();
    if scope.preview.get() {
        scope.cache_instruction.disable_cache();
    }
    let is_caching_allowed = scope.cache_instruction.is_caching_allowed();
    let information = match page_information::create(scope, &request) {
        Ok(information) => Rc::new(information),
        Err(Failure::Response(response, _)) => return Ok(*response),
        Err(Failure::Error(error)) => return Err(error),
    };
    request.page_information = Some(information.clone());

    let typoscript = typoscript(scope, &request, &information, &page_type)?;

    let event = instance
        .events
        .dispatch(|| ShouldUseCachedPageDataIfAvailableEvent {
            request: request.server.clone(),
            should_use_cached_page_data: is_caching_allowed,
        });
    let is_caching_allowed = match event.map_err(listener_error)? {
        Some(event) => event.should_use_cached_page_data,
        None => is_caching_allowed,
    };
    request.page_cache_identifier =
        page_cache::identifier(scope, &request, &information, &typoscript)?;
    if is_caching_allowed
        && let Some((page, tags, lifetime)) = instance
            .page_cache
            .get(&request.page_cache_identifier, scope.globals.exec_time)
    {
        let mut collector = scope.cache_collector.borrow_mut();
        for tag in &tags {
            collector.add_tag(tag, lifetime);
        }
        request.cached_page = Some(page);
    }

    if request.cached_page.is_none()
        && let Some(language) = request.language_or_default()
    {
        let key = if language.typo3_language.is_empty() {
            language.locale.name().to_string()
        } else {
            language.typo3_language.clone()
        };
        let locale = instance.locales.create_locale(&key, None);
        scope
            .page_renderer
            .borrow_mut()
            .set_language(typo3_page_renderer::Locale {
                name: locale.name().to_string(),
                right_to_left: locale.is_right_to_left(),
            });
    }

    if typoscript.page_array.is_none() {
        let message = format!("No page configured for type={page_type}.");
        let reasons = reasons("rendering_instructions.type");
        return if page_type == "0" {
            error_controller::internal_error(scope, &request, &message, reasons)
        } else {
            error_controller::page_not_found(scope, &request, &message, reasons)
        };
    }
    if crate::bridge::ts_truthy(&typoscript.config_array, "debug") {
        return Err(Error::unsupported("config.debug (X-TYPO3-Parsetime)"));
    }
    if crate::bridge::ts_truthy(&typoscript.config_array, "no_cache") {
        scope.cache_instruction.disable_cache();
    }
    request.typoscript = Some(Rc::new(typoscript));
    next(request)
}

/// `FrontendTypoScriptFactory`: the TypoScript of a page for a page type.
pub(super) fn typoscript(
    scope: &Scope<'_>,
    request: &FrontendRequest<'_>,
    information: &PageInformation,
    page_type: &str,
) -> Result<FrontendTypoScript, Error> {
    let instance = scope.instance;
    let condition_environment = scope.condition_environment();
    let frontend_user = scope.frontend_user.borrow().clone();
    let matcher = conditions::matcher(
        &condition_environment,
        request,
        information.id,
        &information.page_record,
        &information.root_line,
        &information.local_root_line,
        frontend_user.as_ref().map(|user| user.borrow()).as_deref(),
    )?;
    let rows: Vec<SysTemplateRow> = information
        .sys_template_rows
        .iter()
        .map(SysTemplateRow::from_row)
        .collect();
    let visibility = scope.context.borrow().visibility;
    let based_on = sys_template_repository::enabled_by_uid(
        &instance.connection,
        &instance.tca,
        scope.access_time(),
        typo3_database::Visibility {
            include_hidden_pages: visibility.include_hidden_pages,
            include_hidden_content: visibility.include_hidden_content,
            include_scheduled_records: visibility.include_scheduled_records,
        },
    )
    .map_err(|error| Error::exception(error.code, error.message))?;
    let site = request
        .site
        .map(|site| site.typoscript_site(&instance.set_registry));
    let factory = FrontendTypoScriptFactory {
        context: &instance.typoscript_context,
        based_on: &based_on,
    };
    let typoscript = factory
        .create(&rows, site.as_ref(), page_type, &mut matcher.evaluator())
        .map_err(|error| Error::exception(error.code, error.message));
    scope.reports.borrow_mut().extend(matcher.take_problems());
    typoscript
}

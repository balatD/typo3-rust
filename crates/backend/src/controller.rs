//! The controllers of the login routes: `LoginController`, `LogoutController`,
//! `AjaxLoginController`, the referrer enforcement of the `RouteDispatcher`, and a placeholder
//! for the backend shell of `/typo3/main`.

use std::cell::RefCell;
use std::rc::Rc;

use typo3_frontend::{Instance, Response};
use typo3_page_renderer::Directive;
use typo3_php::{Array, Key, Value};

use crate::Error;
use crate::application::{
    BackendRequest, RequestId, Scope, backend_path_from_request, backend_uri_from_request,
};
use crate::authentication::BackendUser;
use crate::form_inline_ajax::Children;
use crate::instance::Backend;
use crate::page::{
    backend_settings, page_renderer_error, resource_request, set_up_basic_page_renderer, sitename,
    system_resource_uri,
};
use crate::php::{htmlspecialchars, path, strip_tags, to_string};
use crate::routing::{ReferenceType, Route, RouteRedirect, http_build_query_rfc3986};
use crate::security::RequestToken;
use crate::session::{Cookie, SetCookieBehavior, sanitize_same_site};
use crate::uri_builder::UriBuilder;
use crate::view::{create_view, fluid_error, root_paths, value_string};

const PRIMARY_LOGIN_PROVIDER_COOKIE: &str = "be_lastLoginProvider";

/// Calls the target of a route.
pub(crate) fn dispatch(
    scope: &Scope<'_>,
    request: &BackendRequest,
    route: &Route,
) -> Result<Response, Error> {
    let registry = &scope.instance.extbase().registry;
    if let Some(handler) = registry.backend_route(&route.target) {
        return crate::extbase::handle_route(scope, request, &handler);
    }
    match route.target.as_str() {
        "TYPO3\\CMS\\Backend\\Controller\\LoginController::formAction" => {
            let refresh = request
                .body
                .as_ref()
                .and_then(|body| body.get(&Key::from("loginRefresh")))
                .or_else(|| request.query.get(&Key::from("loginRefresh")))
                .is_some_and(Value::to_bool);
            login_form(scope, request, refresh)
        }
        "TYPO3\\CMS\\Backend\\Controller\\LoginController::refreshAction" => {
            login_form(scope, request, true)
        }
        "TYPO3\\CMS\\Backend\\Controller\\LoginController::requestTokenAction" => {
            request_token_action(scope)
        }
        "TYPO3\\CMS\\Backend\\Controller\\LogoutController::logoutAction" => {
            logout_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\AjaxLoginController::loginAction" => {
            ajax_login_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\AjaxLoginController::logoutAction" => {
            ajax_logout_action(scope)
        }
        "TYPO3\\CMS\\Backend\\Controller\\AjaxLoginController::preflightAction" => {
            ajax_preflight_action(request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\AjaxLoginController::refreshAction" => {
            let logged_in = scope
                .user
                .borrow()
                .as_ref()
                .is_some_and(BackendUser::is_logged_in);
            Ok(json_response(
                &format!("{{\"refresh\":{{\"success\":{logged_in}}}}}"),
                200,
            ))
        }
        "TYPO3\\CMS\\Backend\\Controller\\AjaxLoginController::isTimedOutAction" => {
            ajax_is_timed_out_action(scope)
        }
        "TYPO3\\CMS\\Backend\\Controller\\BackendController::mainAction" => {
            crate::shell::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\BackendController::getModuleMenu" => {
            crate::shell::module_menu_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\BackendController::getTopbar" => {
            crate::shell::topbar_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SystemInformationController::renderMenuAction" => {
            crate::shell::system_information_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ClearCacheController::flushCacheGroupPagesAction" => {
            crate::ajax::clear_cache_action(scope, request, "pages")
        }
        "TYPO3\\CMS\\Backend\\Controller\\ClearCacheController::flushCacheGroupAllAction" => {
            crate::ajax::clear_cache_action(scope, request, "all")
        }
        "TYPO3\\CMS\\Backend\\Controller\\ClearCacheController::flushCachePageAction" => {
            crate::ajax::clear_page_cache_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FileStorage\\TreeController::fetchDataAction" => {
            crate::file_tree::fetch_data(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FileStorage\\TreeController::filterDataAction" => {
            crate::file_tree::filter_data(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FileStorage\\TreeController::fetchRootlineAction" => {
            crate::file_tree::fetch_rootline(scope, request)
        }
        "TYPO3\\CMS\\Filelist\\Controller\\FileListController::handleRequest"
            if request.module.as_deref() == Some("media_management") =>
        {
            crate::file_list::handle_request(scope, request)
        }
        "TYPO3\\CMS\\Filelist\\Controller\\File\\EditFileController::mainAction" => {
            crate::edit_file::main_action(scope, request)
        }
        "TYPO3\\CMS\\Filelist\\Controller\\FileDownloadController::handleRequest" => {
            crate::file_download::handle_request(scope, request)
        }
        "TYPO3\\CMS\\Filelist\\Controller\\FileUpdateOnlineMediaController::handleRequest" => {
            crate::online_media::update_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\OnlineMediaController::mainAction" => {
            crate::online_media::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\OnlineMediaController::createAction" => {
            crate::online_media::create_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\File\\FileController::mainAction" => {
            crate::file_controller::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\File\\FileController::processAjaxRequest" => {
            crate::file_controller::process_ajax_request(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\File\\FileController::fileExistsInFolderAction" => {
            crate::file_controller::file_exists_in_folder_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Resource\\ResourceController::requestThumbnailAction" => {
            crate::thumbnails::request_thumbnail_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Resource\\ResourceController::gatherInformationAction" => {
            crate::file_controller::gather_information_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\AddController::mainAction" => {
            crate::wizard_redirects::add_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\EditController::mainAction" => {
            crate::wizard_redirects::edit_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\ListController::mainAction" => {
            crate::wizard_redirects::list_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\RecordListDownloadController::downloadSettingsAction" => {
            crate::record_list::download::download_settings_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\RecordListDownloadController::handleDownloadRequest" => {
            crate::record_list::download::download_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Resource\\ResourceController::replaceResourceAction" => {
            crate::file_controller::replace_resource_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\SuggestWizardController::searchAction" => {
            crate::suggest::search_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Page\\SortSubPagesController::mainAction" => {
            crate::sort_pages::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\DummyController::mainAction" => {
            crate::sort_pages::dummy_action(scope, request)
        }
        "TYPO3\\CMS\\Core\\Controller\\PasswordGeneratorController::generate" => {
            crate::password_generator::generate_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\LinkController::resourceAction" => {
            crate::file_controller::link_resource_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Resource\\ResourceController::renameResourceAction" => {
            crate::file_controller::rename_resource_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Security\\SudoModeController::moduleAction" => {
            crate::sudo_mode::module_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Security\\SudoModeController::errorAction" => {
            crate::sudo_mode::error_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Security\\SudoModeController::applyAction" => {
            crate::sudo_mode::apply_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Security\\SudoModeController::verifyAction" => {
            crate::sudo_mode::verify_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SetupModuleController::mainAction" => {
            crate::user_settings::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Security\\ContentSecurityPolicy\\CspModuleController::mainAction" => {
            crate::csp::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Security\\ContentSecurityPolicy\\CspAjaxController::handleRequest" => {
            crate::csp::control_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\StateTrackerController::mainAction" => {
            Ok(Response::html("", 200, &[]))
        }
        "TYPO3\\CMS\\Backend\\Controller\\JavaScriptLanguageDomainController::getLanguageDomainAction" => {
            crate::ajax::language_domain_action(scope, request)
        }
        "TYPO3\\CMS\\Core\\Controller\\IconController::getIcon" => {
            crate::ajax::icon_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\UserSettingsController::processAjaxRequest" => {
            crate::ajax::user_settings_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\LiveSearchController::searchAction" => {
            crate::ajax::live_search_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\LiveSearchController::formAction" => {
            crate::ajax::live_search_form_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ColorSchemeController::updateAction" => {
            crate::ajax::color_scheme_update_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ContextMenuController::getContextMenuAction" => {
            crate::context_menu::context_menu_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Page\\TreeController::fetchReadOnlyConfigurationAction" => {
            crate::tree::fetch_read_only_configuration(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Page\\TreeController::fetchConfigurationAction" => {
            crate::tree::fetch_configuration(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Page\\TreeController::fetchDataAction" => {
            crate::tree::fetch_data(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Page\\TreeController::filterDataAction" => {
            crate::tree::filter_data(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Page\\TreeController::fetchRootlineAction" => {
            crate::tree::fetch_rootline(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Page\\TreeController::setTemporaryMountPointAction" => {
            crate::tree::set_temporary_mount_point(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\PageLayoutController::mainAction"
            if request.module.as_deref() == Some("web_layout") =>
        {
            let data = crate::modules::module_data_of(request);
            crate::page_layout::main_action(scope, request, &data)
        }
        "TYPO3\\CMS\\Backend\\Controller\\RecordListController::mainAction"
            if request.module.as_deref() == Some("records") =>
        {
            let data = crate::modules::module_data_of(request);
            crate::record_list::main_action(scope, request, &data)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ColumnSelectorController::showColumnsSelectorAction" => {
            crate::record_list::show_columns_selector_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ColumnSelectorController::updateVisibleColumnsAction" => {
            crate::record_list::update_visible_columns_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ContextualRecordEditController::mainAction" => {
            crate::contextual_record_edit::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\EditDocumentController::mainAction" => {
            crate::edit_document::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\CodeEditor\\TypoScriptReferenceController::loadReference" => {
            crate::code_editor::load_reference(scope)
        }
        "TYPO3\\CMS\\Backend\\Controller\\CodeEditor\\CodeCompletionController::loadCompletions" => {
            crate::code_editor::load_completions(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormSelectTreeAjaxController::fetchDataAction" => {
            crate::form_select_tree_ajax::fetch_data_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormFlexAjaxController::containerAdd" => {
            crate::form_flex_ajax::container_add(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormSlugAjaxController::suggestAction" => {
            crate::form_slug_ajax::suggest_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormInlineAjaxController::createAction" => {
            crate::form_inline_ajax::create_action(Children::Records, scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormInlineAjaxController::detailsAction" => {
            crate::form_inline_ajax::details_action(Children::Records, scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormInlineAjaxController::synchronizeLocalizeAction" => {
            crate::form_inline_ajax::synchronize_localize_action(Children::Records, scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormInlineAjaxController::expandOrCollapseAction" => {
            crate::form_inline_ajax::expand_or_collapse_action(Children::Records, scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormFilesAjaxController::createAction" => {
            crate::form_inline_ajax::create_action(Children::Files, scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormFilesAjaxController::detailsAction" => {
            crate::form_inline_ajax::details_action(Children::Files, scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormFilesAjaxController::synchronizeLocalizeAction" => {
            crate::form_inline_ajax::synchronize_localize_action(Children::Files, scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\FormFilesAjaxController::expandOrCollapseAction" => {
            crate::form_inline_ajax::expand_or_collapse_action(Children::Files, scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\ImageManipulationController::getWizardContent" => {
            crate::image_manipulation::get_wizard_content(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\File\\ImageProcessController::process" => {
            crate::image_manipulation::process(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ContentElement\\ElementHistoryController::mainAction" => {
            crate::record_history::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ContentElement\\ElementInformationController::mainAction" => {
            crate::element_information::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ElementBrowserController::mainAction" => {
            crate::element_browser::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\LinkBrowserController::mainAction" => {
            crate::link_browser::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\LinkBrowserController::encodeTypoLink" => {
            crate::link_browser::encode_typo_link(request)
        }
        "TYPO3\\CMS\\RteCKEditor\\Controller\\BrowseLinksController::mainAction" => {
            crate::link_browser::browse_links_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ClipboardController::processRequest" => {
            crate::clipboard::process_request(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ContextMenuController::clipboardAction" => {
            crate::clipboard::context_menu_clipboard_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ContentElement\\NewContentElementController::handleRequest" => {
            crate::new_content_element::handle_request(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\NewRecordController::mainAction" => {
            crate::new_record::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\NewRecordController::newPageAction" => {
            crate::new_record::new_page_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Page\\NewMultiplePagesController::mainAction" => {
            crate::new_multiple_pages::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\PageWizardController::getDoktypesAction" => {
            crate::page_wizard::get_doktypes(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\PageWizardController::getPageDetailAction" => {
            crate::page_wizard::get_page_detail(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\PageWizardController::getProcessedValueAction" => {
            crate::page_wizard::get_processed_value(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\WizardController::getConfigurationAction" => {
            crate::page_wizard::get_configuration(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\WizardController::submitDataAction" => {
            crate::page_wizard::submit_data(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\LocalizationController::getRecord" => {
            crate::localization::get_record(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\LocalizationController::getTargets" => {
            crate::localization::get_targets(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\LocalizationController::getSources" => {
            crate::localization::get_sources(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\LocalizationController::getModes" => {
            crate::localization::get_modes(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\LocalizationController::getHandlers" => {
            crate::localization::get_handlers(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\LocalizationController::getContent" => {
            crate::localization::get_content(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Wizard\\LocalizationController::localize" => {
            crate::localization::localize(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\Page\\MovePageController::mainAction" => {
            crate::move_wizard::move_page_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\ContentElement\\MoveElementController::mainAction" => {
            crate::move_wizard::move_element_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SimpleDataHandlerController::mainAction" => {
            crate::simple_data_handler::main_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SimpleDataHandlerController::processAjaxRequest" => {
            crate::simple_data_handler::process_ajax_request(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\RecordListController::toggleRecordVisibilityAction" => {
            crate::simple_data_handler::toggle_record_visibility_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SwitchUserController::switchUserAction" => {
            crate::switch_user::switch_user_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SwitchUserController::exitSwitchUserAction" => {
            crate::switch_user::exit_switch_user_action(scope, request)
        }
        "TYPO3\\CMS\\Beuser\\Controller\\PermissionController::handleRequest" => {
            crate::permissions::handle_request(scope, request)
        }
        "TYPO3\\CMS\\Beuser\\Controller\\PermissionController::handleAjaxRequest" => {
            crate::permissions::handle_ajax_request(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SiteConfigurationController::overviewAction" => {
            crate::site_configuration::overview_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SiteConfigurationController::detailAction" => {
            crate::site_configuration::detail_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SiteConfigurationController::editAction" => {
            crate::site_configuration::edit_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SiteConfigurationController::saveAction" => {
            crate::site_configuration_save::save_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SiteConfigurationController::deleteAction" => {
            crate::site_configuration_save::delete_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SiteSettingsController::editAction" => {
            crate::site_settings::edit_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SiteSettingsController::saveAction" => {
            crate::site_settings::save_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SiteSettingsController::dumpAction" => {
            crate::site_settings::dump_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SiteInlineAjaxController::newInlineChildAction" => {
            crate::site_inline_ajax::new_inline_child_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SiteInlineAjaxController::openInlineChildAction" => {
            crate::site_inline_ajax::open_inline_child_action(scope, request)
        }
        "TYPO3\\CMS\\Extbase\\Core\\Bootstrap::handleBackendRequest"
            if crate::extbase::is_registered(scope, request) =>
        {
            crate::extbase::handle_request(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\AboutController::handleRequest" => {
            crate::module_overview::about_action(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\SubmoduleOverviewController::handleRequest"
            if request.module.is_some() =>
        {
            let module = request.module.as_deref().unwrap_or_default();
            crate::module_overview::overview_action(scope, request, module)
        }
        "TYPO3\\CMS\\Info\\Controller\\PageInformationController::handleRequest" => {
            crate::info::overview_action(scope, request)
        }
        "TYPO3\\CMS\\Info\\Controller\\TranslationStatusController::handleRequest" => {
            crate::info::translations_action(scope, request)
        }
        "TYPO3\\CMS\\Reports\\Controller\\RecordStatisticsController::handleRequest" => {
            crate::reports::record_statistics_action(scope, request)
        }
        "TYPO3\\CMS\\Reports\\Controller\\ContentStatisticsController::handleRequest" => {
            crate::reports::content_statistics_action(scope, request)
        }
        "TYPO3\\CMS\\Reports\\Controller\\StatusReportController::handleRequest" => {
            crate::status_report::status_report_action(scope, request)
        }
        "TYPO3\\CMS\\Viewpage\\Controller\\ViewModuleController::handleRequest" => {
            crate::page_preview::handle_request(scope, request)
        }
        target
            if let Some(action) = target
                .strip_prefix("TYPO3\\CMS\\Backend\\Controller\\BookmarkController::") =>
        {
            crate::bookmarks::dispatch(scope, request, action)
        }
        target
            if let Some(target) = target.strip_prefix("TYPO3\\CMS\\Tstemplate\\Controller\\") =>
        {
            crate::typoscript::dispatch(scope, request, target)
        }
        "TYPO3\\CMS\\Backend\\Controller\\PageTsConfig\\PageTsConfigRecordsOverviewController::handleRequest" => {
            crate::typoscript::page_ts_config::records_overview(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\PageTsConfig\\PageTsConfigActiveController::handleRequest" => {
            crate::typoscript::page_ts_config::active(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\PageTsConfig\\PageTsConfigIncludesController::indexAction" => {
            crate::typoscript::page_ts_config::includes(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\PageTsConfig\\PageTsConfigIncludesController::sourceAction" => {
            crate::typoscript::page_ts_config::source(scope, request)
        }
        "TYPO3\\CMS\\Backend\\Controller\\PageTsConfig\\PageTsConfigIncludesController::sourceWithIncludesAction" => {
            crate::typoscript::page_ts_config::source_with_includes(scope, request)
        }
        target if request.module.is_some() && target.starts_with("TYPO3\\CMS\\") => {
            let module = request.module.clone().unwrap_or_default();
            let data = crate::modules::module_data_of(request);
            crate::modules::module_action(scope, request, &module, &data)
        }
        target => Err(Error::unsupported(format!("backend route target {target}"))),
    }
}

/// `new JsonResponse($data)` for an already encoded body.
pub(crate) fn json_response(body: &str, status: u16) -> Response {
    let mut response = Response::new(status);
    response.headers.set(
        "Content-Type",
        vec!["application/json; charset=utf-8".into()],
    );
    response.body = body.to_string();
    response
}

/// A JSON string as `json_encode()` writes it.
pub(crate) fn json_string(text: &str) -> String {
    typo3_php::format::json_encode(&Value::from(text), 0)
        .map(|json| String::from_utf8_lossy(&json).into_owned())
        .unwrap_or_default()
}

fn json(value: &Value) -> String {
    typo3_php::format::json_encode(value, 0)
        .map(|json| String::from_utf8_lossy(&json).into_owned())
        .unwrap_or_default()
}

/// `SetCookieService::applyCookieToResponse()` of the backend user session.
pub(crate) fn apply_session_cookie(
    scope: &Scope<'_>,
    request: &BackendRequest,
    user: &BackendUser,
    mut response: Response,
) -> Response {
    let lifetime = scope.backend.be_int(&["lifetime"]);
    let same_site = sanitize_same_site(
        &scope
            .backend
            .be(&["cookieSameSite"])
            .map(to_string)
            .unwrap_or_else(|| "strict".into())
            .to_ascii_lowercase(),
    );
    let secure = same_site == "none" || request.normalized_params.is_https;
    let cookie_scope = crate::authentication::cookie_scope(scope, request);
    let domain = if cookie_scope.host_only {
        None
    } else {
        Some(cookie_scope.domain.as_str())
    };
    match user.set_cookie {
        SetCookieBehavior::Send => {
            let refresh = lifetime > 0;
            if (user.session.is_new() && lifetime == 0) || refresh {
                let expire = if refresh {
                    scope.globals.exec_time + lifetime
                } else {
                    0
                };
                let value = user.session.jwt(
                    &cookie_scope,
                    scope.globals.now,
                    &scope.backend.hash.encryption_key,
                );
                let cookie = Cookie::new(
                    &user.name,
                    &value,
                    expire,
                    &cookie_scope.path,
                    domain,
                    secure,
                    &same_site,
                );
                response
                    .headers
                    .add("Set-Cookie", vec![cookie.to_header(scope.globals.now)]);
            }
        }
        SetCookieBehavior::Remove => {
            let cookie = Cookie::new(
                &user.name,
                "",
                -1,
                &cookie_scope.path,
                domain,
                secure,
                &same_site,
            );
            response
                .headers
                .add("Set-Cookie", vec![cookie.to_header(scope.globals.now)]);
        }
        SetCookieBehavior::None => {}
    }
    response
}

/// The login providers of `EXTCONF.backend.loginProviders`, sorted by descending `sorting`.
fn login_providers(scope: &Scope<'_>) -> Result<Vec<(String, Array)>, Error> {
    let providers = match path(
        &scope.backend.configuration.extconf,
        &["backend", "loginProviders"],
    ) {
        Some(Value::Array(providers)) => providers.clone(),
        None => Array::new(),
        Some(_) => {
            return Err(Error::exception(
                "RuntimeException",
                1724699173,
                "$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['backend']['loginProviders'] must be an array",
            ));
        }
    };
    if providers.is_empty() {
        return Err(Error::exception(
            "RuntimeException",
            1433417281,
            "No login providers are registered in $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['backend']['loginProviders'].",
        ));
    }
    let mut list: Vec<(String, Array)> = Vec::new();
    for (key, configuration) in providers.iter() {
        let identifier = crate::php::key_string(key);
        let Value::Array(configuration) = configuration else {
            return Err(Error::exception(
                "RuntimeException",
                1433416043,
                format!("Missing configuration for login provider \"{identifier}\"."),
            ));
        };
        for (field, code) in [("label", 1433416044), ("iconIdentifier", 1433416045)] {
            if !configuration
                .get(&Key::from(field))
                .is_some_and(Value::to_bool)
            {
                return Err(Error::exception(
                    "RuntimeException",
                    code,
                    format!("Missing {field} definition for login provider \"{identifier}\"."),
                ));
            }
        }
        if configuration.get(&Key::from("sorting")).is_none() {
            return Err(Error::exception(
                "RuntimeException",
                1433416046,
                format!("Missing sorting definition for login provider \"{identifier}\"."),
            ));
        }
        list.push((identifier, configuration.clone()));
    }
    let sorting = |configuration: &Array| {
        configuration
            .get(&Key::from("sorting"))
            .map(crate::php::to_int)
            .unwrap_or(0)
    };
    // uasort() keeps the order of equal elements
    list.sort_by_key(|entry| std::cmp::Reverse(sorting(&entry.1)));
    Ok(list)
}

/// `resolveLoginProviderIdentifierFromRequest()`.
fn resolve_login_provider(scope: &Scope<'_>, request: &BackendRequest) -> Result<String, Error> {
    let providers = login_providers(scope)?;
    let has = |identifier: &str| providers.iter().any(|(key, _)| key == identifier);
    let mut provider = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("loginProvider")))
        .or_else(|| request.query.get(&Key::from("loginProvider")))
        .map(to_string)
        .unwrap_or_default();
    let cookie = request
        .server
        .cookie_params
        .get(PRIMARY_LOGIN_PROVIDER_COOKIE)
        .cloned()
        .unwrap_or_default();
    let empty = |value: &str| value.is_empty() || value == "0";
    if (empty(&provider) || !has(&provider)) && !empty(&cookie) {
        provider = cookie;
    }
    if empty(&provider) || !has(&provider) {
        provider = providers
            .first()
            .map(|(key, _)| key.clone())
            .unwrap_or_default();
    }
    Ok(provider)
}

/// `LoginController::createLoginLogout()`.
fn login_form(
    scope: &Scope<'_>,
    request: &BackendRequest,
    login_refresh: bool,
) -> Result<Response, Error> {
    let builder = UriBuilder::new(scope, request);
    let logged_in = scope
        .user
        .borrow()
        .as_ref()
        .is_some_and(BackendUser::is_logged_in);
    if logged_in && let Some(response) = check_redirect(scope, request, &builder, login_refresh)? {
        return Ok(response);
    }
    if !logged_in {
        let accept = request
            .server
            .server_params
            .get("HTTP_ACCEPT_LANGUAGE")
            .cloned()
            .unwrap_or_default();
        let preferred = scope
            .backend
            .localization
            .locales
            .preferred_client_language(&accept);
        *scope.language.borrow_mut() = preferred.clone();
        let mut user = scope.user.borrow_mut();
        if let Some(user) = user.as_mut() {
            user.user
                .get_or_insert_with(Array::new)
                .insert("lang", preferred.as_str());
        }
    }
    // $GLOBALS['LANG']: from the user's preferences, or the browser's language without user
    let locales = &scope.backend.localization.locales;
    let locale = if logged_in {
        locales.create_locale_from_user_preferences(Some(&scope.language.borrow()))
    } else {
        locales.create_locale(&scope.language.borrow(), None)
    };
    let language = scope
        .backend
        .localization
        .create_language_service(typo3_localization::LocaleArgument::Locale(&locale));
    let mut renderer = crate::view::page_renderer(scope.instance, scope.backend)?;
    let extension = scope.backend.backend_extension_configuration();
    let extension_value = |name: &str| {
        extension
            .get(&Key::from(name))
            .map(to_string)
            .unwrap_or_default()
    };
    let background = extension_value("loginBackgroundImage");
    if !background.is_empty()
        && let Ok(uri) = system_resource_uri(scope, request, &background)
    {
        let styles = format!(
            "\n            .typo3-login-carousel-control.right,\n            .typo3-login-carousel-control.left,\n            .card-login {{ border: 0; }}\n            .typo3-login {{ background-image: url(\"{}\"); }}\n            .typo3-login-footnote {{ background-color: #000000; color: #ffffff; }}\n        ",
            sanitize_css_variable_value(&uri)
        );
        renderer.add_css_inline_block("loginBackgroundImage", &styles, false, true);
    }
    let highlight = extension_value("loginHighlightColor");
    if !highlight.is_empty() {
        let c = sanitize_css_variable_value(&highlight);
        let styles = format!(
            "\n            .typo3-login {{\n                --typo3-login-highlight: {c};\n            }}\n            .btn-login {{\n                --typo3-btn-color: #fff;\n                --typo3-btn-bg: {c};\n                --typo3-btn-border-color: hsl(from {c} h s calc(l - 5));\n                --typo3-btn-hover-color: #fff;\n                --typo3-btn-hover-bg: hsl(from {c} h s calc(l - 3));\n                --typo3-btn-hover-border-color: hsl(from {c} h s calc(l - 8));\n                --typo3-btn-focus-color: #fff;\n                --typo3-btn-focus-bg: hsl(from {c} h s calc(l - 6));\n                --typo3-btn-focus-border-color: hsl(from {c} h s calc(l - 11));\n                --typo3-btn-disabled-color: #fff;\n                --typo3-btn-disabled-bg: {c};\n                --typo3-btn-disabled-border-color: hsl(from {c} h s calc(l - 5));\n            }}\n            .card-login .card-footer {{ border-color: {c}; }}\n        "
        );
        renderer.add_css_inline_block("loginHighlightColor", &styles, false, true);
    }
    let provider = resolve_login_provider(scope, request)?;
    let redirect = RouteRedirect::from_query(&request.query)?;
    let provider_parameters: Array = [("loginProvider", Value::from(provider.as_str()))]
        .into_iter()
        .collect();
    let (action, form_action_url) = if !logged_in {
        (
            "login",
            builder.build_uri_with_redirect(
                "login",
                &provider_parameters,
                redirect.clone(),
                ReferenceType::AbsolutePath,
            )?,
        )
    } else {
        (
            "logout",
            builder.build_uri_from_route("logout", &Array::new(), ReferenceType::AbsolutePath)?,
        )
    };
    let forget_password_url = builder.build_uri_with_redirect(
        "password_forget",
        &provider_parameters,
        redirect,
        ReferenceType::AbsolutePath,
    )?;
    let nonce = scope
        .security
        .borrow_mut()
        .nonce_pool
        .provide_signing_secret(scope.globals.now);
    let request_token =
        RequestToken::create("core/user-auth/be", scope.globals.now).to_hash_signed_jwt(&nonce);
    let user_record = scope
        .user
        .borrow()
        .as_ref()
        .and_then(|user| user.user.clone());
    let copyright = copyright_notice(scope, &language)?;
    let footnote = strip_tags(extension_value("loginFootnote").trim());
    let providers = login_providers(scope)?;
    let providers_value: Array = providers
        .iter()
        .map(|(key, configuration)| (key.as_str(), Value::Array(configuration.clone())))
        .collect();
    let is_https = request.normalized_params.is_https;
    let news = system_news(scope)?;
    let has_news = !news.is_empty();
    let mut variables: Array = [
        ("copyright", Value::from(copyright)),
        ("loginFootnote", Value::from(footnote)),
        (
            "referrerCheckEnabled",
            Value::Bool(scope.feature("security.backend.enforceReferrer")),
        ),
        ("loginUrl", Value::from(request.server.uri.to_string())),
        ("loginProviderIdentifier", Value::from(provider.as_str())),
        (
            "backendUser",
            user_record.clone().map_or(Value::Null, Value::Array),
        ),
        ("hasLoginError", Value::Bool(is_login_in_progress(request))),
        ("action", Value::from(action)),
        ("formActionUrl", Value::from(form_action_url)),
        ("requestTokenName", Value::from(RequestToken::PARAM_NAME)),
        ("requestTokenValue", Value::from(request_token)),
        ("forgetPasswordUrl", Value::from(forget_password_url)),
        ("loginRefresh", Value::Bool(login_refresh)),
        ("loginProviders", Value::Array(providers_value)),
        ("loginNewsItems", Value::Array(news)),
    ]
    .into_iter()
    .collect();
    set_up_basic_page_renderer(scope, request, &mut renderer, locale.name())?;
    renderer.set_title(&format!("TYPO3 CMS Login: {}", sitename(scope)));
    let provider_class = providers
        .iter()
        .find(|(key, _)| *key == provider)
        .and_then(|(_, configuration)| configuration.get(&Key::from("provider")))
        .map(to_string)
        .unwrap_or_default();
    if provider_class.trim_start_matches('\\')
        != "TYPO3\\CMS\\Backend\\LoginProvider\\UsernamePasswordLoginProvider"
    {
        return Err(Error::unsupported(format!(
            "login provider {provider_class}"
        )));
    }
    // UsernamePasswordLoginProvider::modifyView()
    if is_https {
        let preset = |name: &str| {
            request
                .body
                .as_ref()
                .and_then(|body| body.get(&Key::from(name)))
                .or_else(|| request.query.get(&Key::from(name)))
                .cloned()
                .unwrap_or(Value::Null)
        };
        variables.insert("presetUsername", preset("u"));
        variables.insert("presetPassword", preset("p"));
    }
    variables.insert(
        "enablePasswordReset",
        Value::Bool(password_reset_enabled(scope)?),
    );
    let logo = crate::view_helpers::LoginLogo::markup(
        &scope.backend.resources,
        &resource_request(request),
        &extension_value("loginLogo"),
        &extension_value("loginLogoAlt"),
        &language
            .sl("LLL:EXT:backend/Resources/Private/Language/locallang_login.xlf:typo3.altText")
            .map_err(localization_error)?,
    )?;
    renderer.set_backend(backend_settings(scope, request, locale.name())?);
    let renderer = Rc::new(RefCell::new(renderer));
    let view = create_view(
        scope.instance,
        scope.backend,
        renderer.clone(),
        Some(user_record.unwrap_or_default()),
        &root_paths(
            "EXT:backend/Resources/Private/Templates",
            Some("EXT:backend/Resources/Private/Partials"),
            Some("EXT:backend/Resources/Private/Layouts"),
        ),
        Some(crate::view::ViewRequest {
            site_url: request.normalized_params.site_url.clone(),
            site_path: request.normalized_params.site_path.clone(),
        }),
        scope.globals.exec_time,
    );
    crate::view_helpers::register(
        &view
            .rendering_context()
            .view_helper_resolver()
            .registry()
            .clone(),
        logo,
    );
    if has_news {
        let shell = crate::shell::Shell::new(scope, request)?;
        let context = view.rendering_context();
        let registry = context.view_helper_resolver().registry().clone();
        crate::view_helpers::sanitize::register(&shell, &registry);
        crate::view_helpers::transform::links(&shell)?.register(&registry);
    }
    view.assign_multiple(&variables).map_err(fluid_error)?;
    let content = view
        .render(Some("Login/UserPassLoginForm"))
        .map_err(fluid_error)?;
    let mut renderer = renderer.borrow_mut();
    renderer.set_body_content(&format!("<body>{}", value_string(&content)));
    let html = renderer
        .render(&resource_request(request))
        .map_err(page_renderer_error)?;
    if let Some(nonce) = renderer.nonce() {
        *scope.nonce.borrow_mut() = nonce.clone();
    }
    let mut response = Response::html(&html, 200, &[]);
    append_login_provider_cookie(scope, request, &provider, &providers, &mut response);
    Ok(response)
}

pub(crate) fn localization_error(error: typo3_localization::Error) -> Error {
    match error {
        typo3_localization::Error::Exception {
            class,
            code,
            message,
        } => Error::exception(class, code, message),
        typo3_localization::Error::Php(error) => {
            Error::engine(format!("{}: {}", error.class, error.message))
        }
        typo3_localization::Error::Unsupported(what) => Error::unsupported(what),
    }
}

/// `GeneralUtility::sanitizeCssVariableValue()`.
fn sanitize_css_variable_value(value: &str) -> String {
    htmlspecialchars(&value.replace(['{', '}', '\n', '\r'], ""))
}

/// `checkRedirect()`: a logged-in user goes on to the backend, unless the login is refreshed.
fn check_redirect(
    scope: &Scope<'_>,
    request: &BackendRequest,
    builder: &UriBuilder<'_, '_>,
    login_refresh: bool,
) -> Result<Option<Response>, Error> {
    let configured = {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("logged-in user");
        if login_refresh {
            typo3_authentication::form_protection::restore_session_token_from_registry(
                &scope.auth(),
                user,
            )?;
            return Ok(None);
        }
        typo3_authentication::form_protection::store_session_token_in_registry(
            &scope.auth(),
            user,
        )?;
        let ts_config = user.ts_config(&scope.auth())?;
        path(&ts_config, &["auth.", "BE.", "redirectToURL"])
            .map(to_string)
            .unwrap_or_default()
    };
    let url = if configured.is_empty() {
        let redirect = RouteRedirect::from_query(&request.query)?;
        builder.build_uri_with_redirect(
            "main",
            &Array::new(),
            redirect,
            ReferenceType::AbsolutePath,
        )?
    } else {
        configured
    };
    Ok(Some(Response::redirect(&url, 303, &[])))
}

/// `isLoginInProgress()`.
fn is_login_in_progress(request: &BackendRequest) -> bool {
    let value = |name: &str| {
        request
            .body
            .as_ref()
            .and_then(|body| body.get(&Key::from(name)))
            .or_else(|| request.query.get(&Key::from(name)))
            .cloned()
    };
    value("username").is_some_and(|v| v.to_bool())
        || value("commandLI").is_some_and(|v| v.to_bool())
}

/// `PasswordReset::isEnabled()`.
fn password_reset_enabled(scope: &Scope<'_>) -> Result<bool, Error> {
    if !scope
        .backend
        .be(&["passwordReset"])
        .is_some_and(Value::to_bool)
    {
        return Ok(false);
    }
    let mut restrictions = typo3_database::Restrictions::default();
    restrictions.add(typo3_database::Restriction::RootLevel {
        table_names: Vec::new(),
    });
    restrictions.add(typo3_database::Restriction::Deleted);
    restrictions.add(typo3_database::Restriction::StartTime {
        access_time: scope.globals.access_time(),
    });
    restrictions.add(typo3_database::Restriction::EndTime {
        access_time: scope.globals.access_time(),
    });
    restrictions.add(typo3_database::Restriction::Hidden);
    let mut query = scope.database.query_builder(restrictions);
    let mut conditions = Vec::new();
    for (field, value) in [
        ("username", ""),
        ("username", "_cli_"),
        ("password", ""),
        ("email", ""),
    ] {
        let parameter = query.create_named_parameter(value);
        conditions.push(query.expr().neq(field, &parameter));
    }
    if !scope
        .backend
        .be(&["passwordResetForAdmins"])
        .is_some_and(Value::to_bool)
    {
        let parameter = query.create_named_parameter(0);
        conditions.push(query.expr().eq("admin", &parameter));
    }
    query.select(&["uid"]).from("be_users", None);
    for condition in conditions {
        query.and_where(condition);
    }
    query.set_max_results(1);
    let uid = query
        .fetch_one_value()
        .map_err(typo3_authentication::database::database_error)?;
    Ok(uid.is_some_and(|uid| uid.as_int() > 0))
}

/// `LoginController::getSystemNews()`.
fn system_news(scope: &Scope<'_>) -> Result<Array, Error> {
    let mut query = scope
        .database
        .query_builder(typo3_database::Restrictions::default_container(
            scope.globals.access_time(),
        ));
    query
        .select(&["uid", "title", "content", "crdate"])
        .from("sys_news", None)
        .order_by("crdate", typo3_database::Order::Desc);
    let rows = query
        .fetch_all()
        .map_err(typo3_authentication::database::database_error)?;
    let format = scope.sys_string(&["ddmmyy"]);
    let news = rows.iter().map(|row| {
        let date = match row["crdate"].as_int() {
            0 => String::new(),
            time => crate::php::date(&format, time),
        };
        let news: Array = [
            ("uid", Value::Int(row["uid"].as_int())),
            ("date", Value::from(date)),
            ("header", Value::from(row["title"].as_string())),
            ("content", Value::from(row["content"].as_string())),
        ]
        .into_iter()
        .collect();
        Value::Array(news)
    });
    Ok(news.collect())
}

/// `Typo3Information::getCopyrightNotice()`.
pub(crate) fn copyright_notice(
    scope: &Scope<'_>,
    language: &typo3_localization::LanguageService<'_>,
) -> Result<String, Error> {
    let label = |key: &str| {
        language
            .sl(&format!(
                "LLL:EXT:backend/Resources/Private/Language/locallang_login.xlf:{key}"
            ))
            .map_err(localization_error)
    };
    let sprintf = |format: &str, arguments: &[&str]| -> String {
        let values: Vec<Value> = arguments
            .iter()
            .map(|argument| Value::from(*argument))
            .collect();
        typo3_php::format::sprintf(
            format.as_bytes(),
            &values,
            typo3_php::format::FormatArguments::Variadic,
            &mut typo3_php::Warnings(&mut Vec::new()),
        )
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
    };
    let provider = strip_tags(scope.sys_string(&["loginCopyrightWarrantyProvider"]).trim());
    let url = strip_tags(scope.sys_string(&["loginCopyrightWarrantyURL"]).trim());
    let warranty = if provider.len() >= 2 && url.len() >= 10 {
        sprintf(
            &label("free_software_and_custom_warranty")?,
            &[
                &htmlspecialchars(&provider),
                &format!(
                    "<a href=\"{}\" target=\"_blank\" rel=\"noreferrer\">",
                    htmlspecialchars(&url)
                ),
                "</a>",
            ],
        )
    } else {
        sprintf(
            &label("free_software_and_warranty")?,
            &[
                "<a href=\"https://typo3.org/project/licenses/\" target=\"_blank\" rel=\"noreferrer\">",
                "</a> ",
            ],
        )
    };
    Ok(format!(
        "<a href=\"https://typo3.org/\" target=\"_blank\" rel=\"noreferrer\">{}</a>. {} {} Kasper Sk&aring;rh&oslash;j. {} {} {}{}",
        label("typo3.cms")?,
        label("copyright")?,
        htmlspecialchars(&format!(
            "1998-{}",
            crate::php::date("Y", scope.globals.exec_time)
        )),
        label("extension.copyright")?,
        sprintf(
            &label("extension.trademark")?,
            &[
                "<a href=\"https://typo3.org/trademark\" target=\"_blank\" rel=\"noreferrer\">",
                "</a>"
            ]
        ),
        warranty,
        label("keep.notice")?,
    ))
}

/// `appendLoginProviderCookie()`.
fn append_login_provider_cookie(
    scope: &Scope<'_>,
    request: &BackendRequest,
    provider: &str,
    providers: &[(String, Array)],
    response: &mut Response,
) {
    let primary = providers.first().is_some_and(|(key, _)| key == provider);
    if primary
        && !request
            .server
            .cookie_params
            .contains_key(PRIMARY_LOGIN_PROVIDER_COOKIE)
    {
        return;
    }
    let cookie = Cookie::new(
        PRIMARY_LOGIN_PROVIDER_COOKIE,
        if primary { "" } else { provider },
        if primary {
            1
        } else {
            scope.globals.exec_time + 7_776_000
        },
        &backend_path_from_request(scope, request),
        None,
        request.normalized_params.is_https,
        "strict",
    );
    response
        .headers
        .add("Set-Cookie", vec![cookie.to_header(scope.globals.now)]);
}

/// `LoginController::requestTokenAction()`.
fn request_token_action(scope: &Scope<'_>) -> Result<Response, Error> {
    let nonce = scope
        .security
        .borrow_mut()
        .nonce_pool
        .provide_signing_secret(scope.globals.now);
    let token =
        RequestToken::create("core/user-auth/be", scope.globals.now).to_hash_signed_jwt(&nonce);
    let body: Array = [
        ("headerName", RequestToken::HEADER_NAME),
        ("requestToken", token.as_str()),
    ]
    .into_iter()
    .collect();
    Ok(json_response(&json(&Value::Array(body)), 200))
}

/// `LogoutController::logoutAction()`.
fn logout_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    {
        let mut user = scope.user.borrow_mut();
        let user = user.as_mut().expect("user");
        let username = user
            .user_field("username")
            .map(to_string)
            .unwrap_or_default();
        if !username.is_empty() && username != "0" {
            user.writelog(
                &scope.auth(),
                255,
                2,
                0,
                "User %s logged out from TYPO3 Backend",
                vec![Value::from(username)],
            )?;
            typo3_authentication::form_protection::remove_session_token_from_registry(
                &scope.auth(),
                user,
            )?;
            user.logoff(&scope.auth())?;
        }
    }
    let redirect = request
        .body
        .as_ref()
        .and_then(|body| body.get(&Key::from("redirect")))
        .or_else(|| request.query.get(&Key::from("redirect")))
        .map(to_string)
        .unwrap_or_default();
    if !redirect.is_empty() {
        return Err(Error::unsupported(
            "logout redirect (GeneralUtility::sanitizeLocalUrl)",
        ));
    }
    let url = UriBuilder::new(scope, request).build_uri_from_route(
        "login",
        &Array::new(),
        ReferenceType::AbsoluteUrl,
    )?;
    Ok(Response::redirect(&url, 303, &[]))
}

/// `AjaxLoginController::loginAction()`.
fn ajax_login_action(scope: &Scope<'_>, request: &BackendRequest) -> Result<Response, Error> {
    let mut user = scope.user.borrow_mut();
    let user = user.as_mut().expect("user");
    let success = user.is_logged_in();
    if success {
        let data = user.login_form_data(&crate::authentication::login_request(scope, request));
        let processed = data.status.as_deref() == Some("login")
            && !data.uname.is_empty()
            && data.uname != "0"
            && !data.uident.is_empty()
            && data.uident != "0";
        if processed {
            typo3_authentication::form_protection::restore_session_token_from_registry(
                &scope.auth(),
                user,
            )?;
        }
    }
    Ok(json_response(
        &format!("{{\"login\":{{\"success\":{success}}}}}"),
        200,
    ))
}

/// `AjaxLoginController::logoutAction()`.
fn ajax_logout_action(scope: &Scope<'_>) -> Result<Response, Error> {
    let mut user = scope.user.borrow_mut();
    let user = user.as_mut().expect("user");
    user.logoff(&scope.auth())?;
    let success = user.user_field("uid").is_none();
    Ok(json_response(
        &format!("{{\"logout\":{{\"success\":{success}}}}}"),
        200,
    ))
}

/// `AjaxLoginController::preflightAction()`.
fn ajax_preflight_action(request: &BackendRequest) -> Result<Response, Error> {
    let cookie = !request.server.cookie_params.is_empty();
    let referrer = request
        .server
        .headers
        .get("referer")
        .iter()
        .any(|value| !value.is_empty() && value != "0");
    Ok(json_response(
        &format!("{{\"capabilities\":{{\"cookie\":{cookie},\"referrer\":{referrer}}}}}"),
        200,
    ))
}

/// `AjaxLoginController::isTimedOutAction()`.
fn ajax_is_timed_out_action(scope: &Scope<'_>) -> Result<Response, Error> {
    let user = scope.user.borrow();
    let user = user.as_ref().expect("user");
    let mut session: Array = [
        ("timed_out", false),
        ("will_time_out", false),
        ("locked", false),
    ]
    .into_iter()
    .collect();
    if is_backend_locked(scope) {
        session.insert("locked", true);
    } else if user.user_field("uid").is_none() {
        session.insert("timed_out", true);
    } else {
        let manager = scope.session_manager();
        session.insert("will_time_out", manager.will_expire(&user.session, 120));
        session.insert("expires_in", manager.remaining_lifetime(&user.session));
    }
    let body: Array = [("login", Value::Array(session))].into_iter().collect();
    Ok(json_response(&json(&Value::Array(body)), 200))
}

fn is_backend_locked(scope: &Scope<'_>) -> bool {
    let lock_file = match scope.backend.be_string(&["lockBackendFile"]) {
        file if !file.is_empty() => format!("{}/{file}", scope.instance.environment.project_path),
        _ => format!(
            "{}/typo3conf/LOCK_BACKEND",
            scope.instance.environment.public_path
        ),
    };
    scope.instance.environment.is_file(&lock_file)
}

/// `ReferrerEnforcer::handle()` with the referrer flags of the route.
pub(crate) fn enforce_referrer(
    scope: &Scope<'_>,
    request: &BackendRequest,
    route: &Route,
) -> Result<Option<Response>, Error> {
    let flags: Vec<String> = route
        .referrer
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|flag| !flag.is_empty())
        .map(str::to_string)
        .collect();
    if flags.is_empty() {
        return Ok(None);
    }
    const EMPTY: u8 = 1;
    const SAME_SITE: u8 = 2;
    const SAME_ORIGIN: u8 = 4;
    const CROSS_SITE: u8 = 8;
    let referrer = request
        .server
        .server_params
        .get("HTTP_REFERER")
        .cloned()
        .unwrap_or_default();
    let referrer_type = if referrer.is_empty() {
        EMPTY
    } else if referrer.starts_with(&backend_uri_from_request(scope, request, "")) {
        SAME_ORIGIN | SAME_SITE
    } else if referrer.starts_with(&format!(
        "{}/",
        request.normalized_params.request_host.trim_end_matches('/')
    )) {
        SAME_SITE
    } else {
        CROSS_SITE
    };
    if referrer_type & SAME_ORIGIN != 0 {
        return Ok(None);
    }
    let has = |flag: &str| flags.iter().any(|f| f == flag);
    let refresh_time = request
        .query
        .get(&Key::from("referrer-refresh"))
        .map(crate::php::to_int)
        .unwrap_or(0);
    if refresh_time <= scope.globals.now
        && (has("refresh-always")
            || (referrer_type & EMPTY != 0 && has("refresh-empty"))
            || (referrer_type & SAME_SITE != 0 && has("refresh-same-site"))
            || (referrer_type & CROSS_SITE != 0 && has("refresh-cross-site")))
    {
        let mut uri = request.server.uri.clone();
        let mut query = crate::routing::site_to_php(&typo3_routing::php::parse_str(&uri.query));
        query.insert("referrer-refresh", scope.globals.now + 5);
        uri.query = http_build_query_rfc3986(&query);
        let script = system_resource_uri(
            scope,
            request,
            "EXT:core/Resources/Public/JavaScript/referrer-refresh.js",
        )?;
        let mut attributes = vec![("src".to_string(), script)];
        if request.has_nonce {
            attributes.push((
                "nonce".into(),
                scope
                    .nonce
                    .borrow_mut()
                    .consume_static(Directive::ScriptSrcElem),
            ));
        }
        let attributes: Vec<String> = attributes
            .iter()
            .map(|(name, value)| format!("{name}=\"{}\"", htmlspecialchars(value)))
            .collect();
        return Ok(Some(Response::html(
            &format!(
                "<html><head><link rel=\"icon\" href=\"data:image/svg+xml,\"></head><body><a href=\"{}\" id=\"referrer-refresh\">&nbsp;</a><script {}></script></body></html>",
                htmlspecialchars(&uri.to_string()),
                attributes.join(" ")
            ),
            200,
            &[],
        )));
    }
    if !has("required") {
        return Ok(None);
    }
    let (class, code) = match referrer_type & EMPTY {
        0 => ("Invalid", 1588095936),
        _ => ("Missing", 1588095935),
    };
    Err(Error::exception(
        &format!("TYPO3\\CMS\\Core\\Http\\Security\\{class}ReferrerException"),
        code,
        format!("{class} referrer for {}", route.path),
    ))
}

/// `ErrorPageController::errorAction()`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn error_page(
    instance: &Instance,
    backend: &Backend,
    request_id: &RequestId,
    exec_time: i64,
    title: &str,
    message: &str,
    code: i64,
    status: u16,
) -> Result<String, Error> {
    crate::view::error_page(
        instance, backend, request_id, exec_time, title, message, code, status,
    )
}

//! `Controller\BackendUserController`.

use typo3_extbase::domain_object::DomainObject;
use typo3_extbase::mvc::{
    ActionArguments, ActionContext, ActionTarget, Controller, Forward, ModuleButton, ModuleHost,
    ModuleMenu, ModuleShortcut, ModuleView, Request, Response,
};
use typo3_extbase::pagination::{Pagination, Paginator};
use typo3_extbase::reflection::{ClassSchema, Method, Parameter, Type};
use typo3_extbase::{Error, Extbase, Result};
use typo3_fluid_typo3::php::value_to_string;
use typo3_php::array::ArrayPath;
use typo3_php::operators::to_array;
use typo3_php::{Array, Key, Value};

use crate::class;
use crate::event::{
    AfterBackendGroupFilterListIsAssembledEvent, AfterFilemountsListIsAssembledEvent,
};
use crate::information::{group_information, user_information};
use crate::model::{self, DEMAND, GROUP_DEMAND};
use crate::repository::{self, FILE_MOUNTS, GROUPS, USERS, repository};

const MODULE: &str = "backend_user_management";
const ITEMS_PER_PAGE: i64 = 50;
const USER_LIST: &str = "compareUserList";
const GROUP_LIST: &str = "compareGroupUidList";
/// The actions the module opens with the next time.
const DEFAULT_ACTIONS: [&str; 4] = ["list", "groups", "online", "filemounts"];
const FLASH_ERROR: i64 = 2;
const FLASH_OK: i64 = 0;

pub(crate) struct BackendUserController;

fn label(context: &ActionContext, key: &str) -> Result<String> {
    let label = context.translate(
        &format!("LLL:EXT:beuser/Resources/Private/Language/locallang.xlf:{key}"),
        "beuser",
        None,
    )?;
    Ok(label.unwrap_or_default())
}

/// `$moduleData->get($name, [])` as array.
fn list_of(context: &ActionContext, name: &str) -> Result<Array> {
    let data = context.module_host()?.module_data().borrow();
    Ok(data.at(&[name]).map(to_array).unwrap_or_default())
}

/// `$moduleData->set()`.
fn set_module_data(context: &ActionContext, name: &str, value: Array) -> Result<()> {
    let data = context.module_host()?.module_data();
    data.borrow_mut().insert(name, value);
    Ok(())
}

/// The uids of a compare list.
fn compare_list(context: &ActionContext, name: &str) -> Result<Vec<i64>> {
    let list = list_of(context, name)?;
    Ok(list
        .keys()
        .map(|key| typo3_fluid_typo3::php::to_int(&key.to_value()))
        .collect())
}

fn route_uri(context: &ActionContext, route: &str, parameters: &Array) -> Result<String> {
    let fluid = context.extbase.services().fluid();
    let builder = fluid.services().backend_uri_builder.clone();
    let builder = builder.ok_or_else(|| Error::unsupported("a module without backend routes"))?;
    Ok(builder.build_uri_from_route(route, parameters, "absolute")?)
}

/// `$this->uriBuilder->uriFor($action)`.
fn action_uri(context: &mut ActionContext, action: &str) -> Result<String> {
    context.uri_builder.uri_for(&ActionTarget {
        action: Some(action),
        ..ActionTarget::default()
    })
}

fn redirect(context: &mut ActionContext, action: &str) -> Result<Response> {
    context.redirect(action, None, None, &Array::new())
}

/// A button to edit (`$uid`) or create a record.
struct RecordButton<'a> {
    label: &'a str,
    table: &'a str,
    uid: Option<i64>,
    /// Whether the form belongs to this module.
    with_module: bool,
    /// The field that is set in a new record.
    preset: Option<&'a str>,
    group: i64,
}

impl RecordButton<'_> {
    fn build(&self, context: &ActionContext) -> Result<ModuleButton> {
        let mut parameters = Array::new();
        let (uid, command, icon) = match self.uid {
            Some(uid) => (uid, "edit", "actions-open"),
            None => (0, "new", "actions-plus"),
        };
        parameters.set_at(&["edit", self.table, &uid.to_string()], command);
        if self.with_module {
            parameters.insert("module", MODULE);
        }
        let request = context.extbase.services().request();
        parameters.insert("returnUrl", request.normalized_params.request_uri);
        if let Some(field) = self.preset {
            parameters.set_at(&["defVals", self.table, field], 1);
        }
        Ok(ModuleButton {
            icon: icon.into(),
            title: context
                .translate(self.label, "beuser", None)?
                .unwrap_or_default(),
            href: route_uri(context, "record_edit", &parameters)?,
            group: self.group,
        })
    }
}

/// `ComponentFactory::createBackButton()`.
fn back_button(context: &ActionContext, href: String) -> Result<ModuleButton> {
    let utility = context.module_host()?.utility();
    let title = utility
        .sl("LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.goBack")
        .map_err(crate::backend_error)?;
    Ok(ModuleButton {
        icon: "actions-view-go-back".into(),
        title,
        href,
        group: 1,
    })
}

const CORE_EDIT: &str = "LLL:EXT:core/Resources/Private/Language/locallang_core.xlf:labels.edit";

/// `initializeAction()` and `initializeView()`.
fn module_view(context: &ActionContext, template: &str) -> Result<ModuleView> {
    let mut view = context.module_view(template);
    view.title = context
        .translate("beuser.modules.user_management:title", "", None)?
        .unwrap_or_default();
    view.normal_layout = true;
    view.shows_flash_messages = true;
    let variables = context.extbase.services().configuration_variables();
    for (name, setting) in [("dateFormat", "ddmmyy"), ("timeFormat", "hhmm")] {
        let format = variables.at(&["SYS", setting]).cloned();
        view.variables.insert(name, format.unwrap_or(Value::Null));
    }
    for module in [
        "@typo3/backend/context-menu.js",
        "@typo3/backend/modal.js",
        "@typo3/backend/element/status-indicator-element.js",
        "@typo3/beuser/backend-user-listing.js",
    ] {
        view.java_script_modules.push(module.into());
    }
    Ok(view)
}

/// `addMainMenu()`.
fn main_menu(context: &mut ActionContext, current: &str) -> Result<ModuleMenu> {
    let title = context.translate(
        "LLL:EXT:backend/Resources/Private/Language/locallang.xlf:modulemenu.label",
        "backend",
        None,
    )?;
    let mut menu = ModuleMenu {
        label: title.unwrap_or_default(),
        items: Vec::new(),
    };
    // Item, label, action of the link, whether only its own page has it
    for (item, key, action, only_current) in [
        ("list", "backendUsers", "list", false),
        ("show", "backendUserDetails", "show", true),
        ("compare", "compareBackendUsers", "list", true),
        ("groups", "backendUserGroupsMenu", "groups", false),
        ("showGroup", "backendUserGroupDetails", "showGroup", true),
        (
            "compareGroups",
            "compareBackendUsersGroups",
            "compareGroups",
            true,
        ),
        ("online", "onlineUsers", "online", false),
        ("filemounts", "filemounts", "filemounts", false),
    ] {
        if !only_current || item == current {
            let uri = action_uri(context, action)?;
            menu.items
                .push((label(context, key)?, uri, item == current));
        }
    }
    Ok(menu)
}

fn shortcut(display_name: String, arguments: Array) -> Option<ModuleShortcut> {
    Some(ModuleShortcut {
        route: MODULE.into(),
        display_name,
        arguments,
    })
}

fn action_argument(action: &str) -> Array {
    [("action", action)].into_iter().collect()
}

/// `getOnlineBackendUsers()`.
fn online_users(context: &ActionContext) -> Result<Array> {
    let utility = context.module_host()?.utility();
    let sessions = repository::sorted_sessions(&utility.auth)?;
    Ok(sessions
        .iter()
        .map(|session| (Key::Int(session.user), Value::Bool(true)))
        .collect())
}

fn debug_information(context: &ActionContext) -> Result<bool> {
    let utility = context.module_host()?.utility();
    Ok(utility.shall_display_debug_information())
}

/// The variables of a paginated list.
fn assign_page(view: &mut ModuleView, paginator: Paginator) {
    view.variables
        .insert("paginator", Value::object(paginator.clone()));
    view.variables
        .insert("pagination", Value::object(Pagination::simple(paginator)));
}

/// The domain object `name` of a filter form: from the request or, after "Reset" and without a
/// form, from the module data, which it is stored in.
fn filter_of(
    context: &ActionContext,
    arguments: &ActionArguments,
    name: &str,
    from_uc: fn(&Extbase, &Array) -> Result<std::rc::Rc<DomainObject>>,
    for_uc: fn(&DomainObject) -> Result<Array>,
) -> Result<std::rc::Rc<DomainObject>> {
    let mut filter = arguments.object(name);
    if value_to_string(&arguments.value("operation"))? == "reset-filters" {
        set_module_data(context, name, Array::new())?;
        filter = None;
    }
    let filter = match filter {
        Some(filter) => {
            set_module_data(context, name, for_uc(&filter)?)?;
            filter
        }
        None => from_uc(&context.extbase, &list_of(context, name)?)?,
    };
    context.push_module_data()?;
    Ok(filter)
}

fn page_of(arguments: &ActionArguments) -> i64 {
    typo3_fluid_typo3::php::to_int(&arguments.value("currentPage"))
}

fn uid_of(arguments: &ActionArguments, name: &str) -> i64 {
    typo3_fluid_typo3::php::to_int(&arguments.value(name))
}

impl BackendUserController {
    fn list(&self, context: &mut ActionContext, arguments: &ActionArguments) -> Result<Response> {
        let extbase = context.extbase.clone();
        let demand = filter_of(
            context,
            arguments,
            "demand",
            model::demand_from_uc,
            model::demand_for_uc,
        )?;
        let compared = compare_list(context, USER_LIST)?;
        let users = repository::find_demanded(&extbase, &demand)?;
        let paginator = Paginator::of_query_result(&users, page_of(arguments), ITEMS_PER_PAGE)?;
        let mut groups: Array = [""].into_iter().collect();
        for group in repository(&extbase, GROUPS)?.find_all()?.to_vec()? {
            groups.push(group.to_value());
        }
        let event = extbase.dispatch(|| AfterBackendGroupFilterListIsAssembledEvent {
            request: context.request.clone(),
            backend_groups: groups.clone(),
        })?;
        let groups = event.map_or(groups, |event| event.backend_groups);

        let mut view = module_view(context, "BackendUser/List")?;
        let compared_users = if compared.is_empty() {
            "".into()
        } else {
            repository::find_users(&extbase, &compared)?.to_value()?
        };
        let current = extbase.services().backend_user()?;
        let compared: Array = compared
            .iter()
            .map(|uid| (Key::Int(*uid), Value::Int(*uid)))
            .collect();
        assign_page(&mut view, paginator);
        for (name, value) in [
            ("onlineBackendUsers", online_users(context)?.into()),
            ("demand", demand.to_value()),
            ("totalAmountOfBackendUsers", Value::Int(users.len()? as i64)),
            ("backendUserGroups", groups.into()),
            ("compareUserUidList", compared.into()),
            (
                "currentUserUid",
                current.user_id().map_or(Value::Null, Value::Int),
            ),
            ("compareUserList", compared_users),
        ] {
            view.variables.insert(name, value);
        }
        view.menu = Some(main_menu(context, "list")?);
        let button = |label, with_module, preset, group| {
            RecordButton {
                label,
                table: "be_users",
                uid: None,
                with_module,
                preset,
                group,
            }
            .build(context)
        };
        view.buttons = vec![
            button(
                "LLL:EXT:beuser/Resources/Private/Language/locallang.xlf:btn.editor.create",
                true,
                None,
                1,
            )?,
            button(
                "LLL:EXT:beuser/Resources/Private/Language/locallang.xlf:btn.admin.create",
                false,
                Some("admin"),
                2,
            )?,
        ];
        view.shortcut = shortcut(label(context, "backendUsers")?, action_argument("list"));
        view.java_script_modules
            .push("@typo3/backend/switch-user.js".into());
        Ok(context.module_response(view))
    }

    fn online(&self, context: &mut ActionContext) -> Result<Response> {
        let utility = context.module_host()?.utility();
        let mut uids = Vec::new();
        for session in repository::sessions(&utility.auth)? {
            if !uids.contains(&session.user) {
                uids.push(session.user);
            }
        }
        let sessions = repository::sorted_sessions(&utility.auth)?;
        let mut users = Array::new();
        for user in repository::find_users(&context.extbase, &uids)?.to_vec()? {
            let own: Array = (0..)
                .zip(&sessions)
                .filter(|(_, session)| Some(session.user) == user.uid())
                .map(|(index, session)| (Key::Int(index), session.to_value()))
                .collect();
            let entry: Array = [("backendUser", user.to_value()), ("sessions", own.into())]
                .into_iter()
                .collect();
            users.push(Value::Array(entry));
        }
        let current = context.extbase.services().backend_user()?;
        let current = utility
            .auth
            .session_manager()
            .persisted_identifier(&current.session);
        let mut view = module_view(context, "BackendUser/Online")?;
        view.variables.insert("onlineUsersAndSessions", users);
        view.variables.insert("currentSessionId", current);
        view.menu = Some(main_menu(context, "online")?);
        view.shortcut = shortcut(label(context, "onlineUsers")?, action_argument("online"));
        Ok(context.module_response(view))
    }

    fn show(&self, context: &mut ActionContext, uid: i64) -> Result<Response> {
        let data = user_information(&context.extbase, context.module_host()?, uid)?;
        self.details(context, uid, data, &Details::USER)
    }

    fn show_group(&self, context: &mut ActionContext, uid: i64) -> Result<Response> {
        let data = group_information(&context.extbase, context.module_host()?, uid)?;
        self.details(context, uid, data, &Details::GROUP)
    }

    /// The page of a user or a group.
    fn details(
        &self,
        context: &mut ActionContext,
        uid: i64,
        data: Array,
        details: &Details,
    ) -> Result<Response> {
        let title = match data.at(&details.title) {
            Some(title) if title.to_bool() => format!(": {}", value_to_string(title)?),
            _ => String::new(),
        };
        let mut view = module_view(context, details.template)?;
        view.variables.insert("data", data);
        view.variables
            .insert("showUid", debug_information(context)?);
        view.menu = Some(main_menu(context, details.action)?);
        let button = |label, uid, group| {
            RecordButton {
                label,
                table: details.table,
                uid,
                with_module: details.with_module,
                preset: None,
                group,
            }
            .build(context)
        };
        view.buttons = vec![
            back_button(context, route_uri(context, MODULE, &(details.back)())?)?,
            button(CORE_EDIT, Some(uid), 2)?,
            button(details.create_label, None, 3)?,
        ];
        let mut arguments = action_argument(details.action);
        arguments.insert("uid", uid);
        let name = label(context, details.label)?;
        view.shortcut = shortcut(name + &title, arguments);
        Ok(context.module_response(view))
    }

    fn compare(&self, context: &mut ActionContext) -> Result<Response> {
        let list = compare_list(context, USER_LIST)?;
        if list.is_empty() {
            return redirect(context, "list");
        }
        let mut data = Array::new();
        for uid in list {
            let user = user_information(&context.extbase, context.module_host()?, uid)?;
            if !user.is_empty() {
                data.push(Value::Array(user));
            }
        }
        let mut view = module_view(context, "BackendUser/Compare")?;
        view.variables.insert("compareUserList", data);
        view.variables
            .insert("onlineBackendUsers", online_users(context)?);
        view.variables
            .insert("showUid", debug_information(context)?);
        view.menu = Some(main_menu(context, "compare")?);
        let back = route_uri(context, MODULE, &Array::new())?;
        view.buttons = vec![back_button(context, back)?];
        view.shortcut = shortcut(
            label(context, "compareBackendUsers")?,
            action_argument("compare"),
        );
        Ok(context.module_response(view))
    }

    fn compare_groups(&self, context: &mut ActionContext) -> Result<Response> {
        let mut data = Array::new();
        for uid in compare_list(context, GROUP_LIST)? {
            let group = group_information(&context.extbase, context.module_host()?, uid)?;
            if !group.is_empty() {
                data.push(Value::Array(group));
            }
        }
        if data.is_empty() {
            return redirect(context, "groups");
        }
        let mut view = module_view(context, "BackendUserGroup/Compare")?;
        view.variables.insert("compareGroupList", data);
        view.variables
            .insert("showUid", debug_information(context)?);
        view.menu = Some(main_menu(context, "compareGroups")?);
        let back = action_uri(context, "groups")?;
        view.buttons = vec![back_button(context, back)?];
        view.shortcut = shortcut(
            label(context, "compareBackendUsersGroups")?,
            action_argument("compareGroups"),
        );
        Ok(context.module_response(view))
    }

    fn groups(&self, context: &mut ActionContext, arguments: &ActionArguments) -> Result<Response> {
        let extbase = context.extbase.clone();
        let demand = filter_of(
            context,
            arguments,
            "userGroupDto",
            model::group_demand_from_uc,
            |demand| Ok([("title", demand.read("title")?)].into_iter().collect()),
        )?;
        let groups = repository::find_by_filter(&extbase, &demand)?;
        let paginator = Paginator::of_query_result(&groups, page_of(arguments), ITEMS_PER_PAGE)?;
        let compared = compare_list(context, GROUP_LIST)?;
        let compared_groups: Array = if compared.is_empty() {
            Array::new()
        } else {
            let groups = repository::find_groups(&extbase, &compared)?;
            groups.into_iter().map(Value::Array).collect()
        };
        let mut view = module_view(context, "BackendUserGroup/List")?;
        assign_page(&mut view, paginator);
        let compared: Array = compared
            .iter()
            .map(|uid| (Key::Int(*uid), Value::Int(1)))
            .collect();
        for (name, value) in [
            (
                "totalAmountOfBackendUserGroups",
                Value::Int(groups.len()? as i64),
            ),
            ("compareGroupUidList", compared.into()),
            ("compareGroupList", compared_groups.into()),
            ("userGroupDto", demand.to_value()),
        ] {
            view.variables.insert(name, value);
        }
        view.menu = Some(main_menu(context, "groups")?);
        view.buttons =
            vec![self.create_button(context, "btn.backendUserGroup.create", "be_groups")?];
        view.shortcut = shortcut(
            label(context, "backendUserGroupsMenu")?,
            action_argument("groups"),
        );
        Ok(context.module_response(view))
    }

    fn create_button(
        &self,
        context: &ActionContext,
        label: &str,
        table: &str,
    ) -> Result<ModuleButton> {
        RecordButton {
            label: &format!("LLL:EXT:beuser/Resources/Private/Language/locallang.xlf:{label}"),
            table,
            uid: None,
            with_module: true,
            preset: None,
            group: 1,
        }
        .build(context)
    }

    fn file_mounts(
        &self,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let extbase = context.extbase.clone();
        let mounts: Array = repository(&extbase, FILE_MOUNTS)?
            .find_all()?
            .to_vec()?
            .iter()
            .map(|mount| mount.to_value())
            .collect();
        let event = extbase.dispatch(|| AfterFilemountsListIsAssembledEvent {
            request: context.request.clone(),
            filemounts: mounts.clone(),
        })?;
        let mounts = event.map_or(mounts, |event| event.filemounts);
        let mut view = module_view(context, "Filemount/List")?;
        view.menu = Some(main_menu(context, "filemounts")?);
        let paginator = Paginator::of_array(&mounts, page_of(arguments), ITEMS_PER_PAGE)?;
        assign_page(&mut view, paginator);
        view.variables
            .insert("totalAmountOfFilemounts", mounts.len() as i64);
        view.buttons = vec![self.create_button(context, "filemount.create", "sys_filemounts")?];
        Ok(context.module_response(view))
    }

    fn initiate_password_reset(&self, context: &mut ActionContext, uid: i64) -> Result<Response> {
        let user = repository(&context.extbase, USERS)?.find_by_uid(uid)?;
        let current = context.extbase.services().backend_user()?;
        let user = match user {
            Some(user) if model::is_password_reset_enabled(&user)? && current.is_admin() => user,
            _ => {
                let text = label(context, "flashMessage.resetPassword.error.text")?;
                let title = label(context, "flashMessage.resetPassword.error.title")?;
                context.add_flash_message(&text, &title, FLASH_ERROR)?;
                return redirect(context, "list");
            }
        };
        let email = value_to_string(&user.read("email")?)?;
        context.module_host()?.initiate_password_reset(&email, None)?;
        let text = context.translate(
            "LLL:EXT:beuser/Resources/Private/Language/locallang.xlf:flashMessage.resetPassword.success.text",
            "beuser",
            Some(&[Value::from(email)].into_iter().collect()),
        )?;
        let title = label(context, "flashMessage.resetPassword.success.title")?;
        context.add_flash_message(&text.unwrap_or_default(), &title, FLASH_OK)?;
        redirect(context, "list")
    }

    fn terminate_session(&self, context: &mut ActionContext, id: &str) -> Result<Response> {
        let utility = context.module_host()?.utility();
        if utility.auth.session_manager().remove_by_identifier(id)? {
            let text = label(
                context,
                "backendUser.online.flashMessage.terminateSessionSuccess",
            )?;
            context.add_flash_message(&text, "", FLASH_OK)?;
        }
        redirect(context, "online")
    }

    /// The actions that change a compare list; `None` clears it.
    fn change_list(
        &self,
        context: &mut ActionContext,
        name: &str,
        change: Option<(i64, bool)>,
    ) -> Result<()> {
        let mut list = Array::new();
        if let Some((uid, is_compared)) = change {
            list = list_of(context, name)?;
            if is_compared {
                list.insert(uid, true);
            } else {
                list.remove(&Key::Int(uid));
            }
        }
        set_module_data(context, name, list)?;
        context.push_module_data()
    }
}

/// What the pages of users and groups differ in.
struct Details {
    action: &'static str,
    template: &'static str,
    table: &'static str,
    label: &'static str,
    title: [&'static str; 2],
    create_label: &'static str,
    with_module: bool,
    /// The parameters of the way back.
    back: fn() -> Array,
}

impl Details {
    const USER: Self = Self {
        action: "show",
        template: "BackendUser/Show",
        table: "be_users",
        label: "backendUser",
        title: ["user", "username"],
        create_label: "LLL:EXT:beuser/Resources/Private/Language/locallang.xlf:btn.backendUser.create",
        with_module: true,
        back: Array::new,
    };
    const GROUP: Self = Self {
        action: "showGroup",
        template: "BackendUserGroup/Show",
        table: "be_groups",
        label: "backendUserGroup",
        title: ["group", "title"],
        create_label: "LLL:EXT:beuser/Resources/Private/Language/locallang.xlf:btn.backendUserGroup.create",
        with_module: false,
        back: || action_argument("groups"),
    };
}

impl Controller for BackendUserController {
    fn schema(&self) -> ClassSchema {
        let int = |name: &str| Parameter::new(name, Type::int());
        let page = || int("currentPage").default(1);
        let filter = |name: &str, class: &str| {
            Parameter::new(name, Type::object(class).nullable()).default(Value::Null)
        };
        let operation = || Parameter::new("operation", Type::string()).default("");
        let remove = |name: &str| {
            Method::action(name)
                .parameter(int("uid"))
                .parameter(int("redirectToCompare").default(0))
        };
        let schema = ClassSchema::controller(class!("Controller\\BackendUserController"))
            .method(
                Method::action("listAction")
                    .parameter(filter("demand", DEMAND))
                    .parameter(page())
                    .parameter(operation()),
            )
            .method(Method::action("showAction").parameter(int("uid").default(0)))
            .method(Method::action("initiatePasswordResetAction").parameter(int("user")))
            .method(Method::action("addToCompareListAction").parameter(int("uid")))
            .method(remove("removeFromCompareListAction"))
            .method(
                Method::action("terminateBackendUserSessionAction")
                    .parameter(Parameter::new("sessionId", Type::string())),
            )
            .method(
                Method::action("groupsAction")
                    .parameter(filter("userGroupDto", GROUP_DEMAND))
                    .parameter(page())
                    .parameter(operation()),
            )
            .method(Method::action("showGroupAction").parameter(int("uid").default(0)))
            .method(Method::action("addGroupToCompareListAction").parameter(int("uid")))
            .method(remove("removeGroupFromCompareListAction"))
            .method(Method::action("filemountsAction").parameter(page()));
        [
            "indexAction",
            "onlineAction",
            "compareAction",
            "removeAllFromCompareListAction",
            "compareGroupsAction",
            "removeAllGroupsFromCompareListAction",
        ]
        .into_iter()
        .fold(schema, |schema, name| schema.method(Method::action(name)))
    }

    /// `processRequest()`: remembers the list the module opens with.
    fn before_request(&self, request: &Request, host: Option<&dyn ModuleHost>) -> Result<()> {
        let action = request.argument("action");
        let action = action.map_or(Ok(String::new()), value_to_string)?;
        let Some(host) = host.filter(|_| DEFAULT_ACTIONS.contains(&action.as_str())) else {
            return Ok(());
        };
        let stored = host.module_data().borrow().at(&["defaultAction"]).cloned();
        if stored.as_ref().map_or(Ok(String::new()), value_to_string)? == action {
            return Ok(());
        }
        host.module_data()
            .borrow_mut()
            .insert("defaultAction", action);
        host.push_module_data(&request.plugin_name)
    }

    fn initialize_action(&self, method: &str, context: &mut ActionContext) -> Result<()> {
        match method {
            "initiatePasswordResetAction"
            | "addToCompareListAction"
            | "removeFromCompareListAction"
            | "removeAllFromCompareListAction"
            | "terminateBackendUserSessionAction"
            | "addGroupToCompareListAction"
            | "removeGroupFromCompareListAction"
            | "removeAllGroupsFromCompareListAction" => context.assert_allowed_http_method("POST"),
            _ => Ok(()),
        }
    }

    fn call_action(
        &self,
        method: &str,
        context: &mut ActionContext,
        arguments: &ActionArguments,
    ) -> Result<Response> {
        let uid = uid_of(arguments, "uid");
        let to_compare = uid_of(arguments, "redirectToCompare") != 0;
        match method {
            "indexAction" => {
                let data = context.module_host()?.module_data().borrow();
                let action = data.at(&["defaultAction"]);
                let action = action.map_or(Ok(String::new()), value_to_string)?;
                let action = DEFAULT_ACTIONS.iter().find(|default| **default == action);
                Ok(Response::forward(Forward::to(action.unwrap_or(&"list"))))
            }
            "listAction" => self.list(context, arguments),
            "onlineAction" => self.online(context),
            "showAction" => self.show(context, uid),
            "compareAction" => self.compare(context),
            "initiatePasswordResetAction" => {
                self.initiate_password_reset(context, uid_of(arguments, "user"))
            }
            "addToCompareListAction" => {
                self.change_list(context, USER_LIST, Some((uid, true)))?;
                redirect(context, "list")
            }
            "removeFromCompareListAction" => {
                self.change_list(context, USER_LIST, Some((uid, false)))?;
                redirect(context, if to_compare { "compare" } else { "list" })
            }
            "removeAllFromCompareListAction" => {
                self.change_list(context, USER_LIST, None)?;
                redirect(context, "list")
            }
            "terminateBackendUserSessionAction" => {
                let id = value_to_string(&arguments.value("sessionId"))?;
                self.terminate_session(context, &id)
            }
            "groupsAction" => self.groups(context, arguments),
            "showGroupAction" => self.show_group(context, uid),
            "compareGroupsAction" => self.compare_groups(context),
            "addGroupToCompareListAction" => {
                self.change_list(context, GROUP_LIST, Some((uid, true)))?;
                redirect(context, "groups")
            }
            "removeGroupFromCompareListAction" => {
                self.change_list(context, GROUP_LIST, Some((uid, false)))?;
                let action = if to_compare {
                    "compareGroups"
                } else {
                    "groups"
                };
                redirect(context, action)
            }
            "removeAllGroupsFromCompareListAction" => {
                self.change_list(context, GROUP_LIST, None)?;
                redirect(context, "groups")
            }
            "filemountsAction" => self.file_mounts(context, arguments),
            _ => context.unknown_action(method),
        }
    }
}

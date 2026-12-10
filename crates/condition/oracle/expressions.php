<?php

declare(strict_types=1);

/**
 * Hand-written condition expressions of the condition oracle, covering every variable,
 * function and object method the resolver exposes. The repository's own conditions are
 * collected by ConditionOracleTest::repositoryConditions().
 */
return [
    // Symfony ExpressionLanguage basics and upstream ResolverTest
    '1+1', '1 < 2', '2 < 1', 'true', 'false', 'true != false', 'true < false', '1 == 1',
    '"foo" matches "/bar/"', 'not ("foo" matches "/bar/")', '[1, 2] == [1, 2]', 'foo == "foo"',
    '1 === ===', 'unknownFunction()', 'constant("PHP_INT_MAX")', 'min(1, 2)', '1 / 0', '"abc" ~ 1',
    'null ?? "default"', 'undefinedVariable ?? "fallback"', '"" ', '0', '"0"', '[]', '[0]',
    'loginUser("*")', 'getTSFE() && getTSFE().id == 42', 'usergroup(11)',
    '{$tx_my_extension.settings.feature1Enabled} == 1', '1 == {$anUndefinedSetting}', '{$foo}',

    // applicationContext and typo3
    'applicationContext', 'applicationContext == "Testing"', 'applicationContext == "Development"',
    'applicationContext matches "/^Production/"', 'applicationContext starts with "Production"',
    'typo3', 'typo3.version', 'typo3.branch', 'typo3.devIpMask', 'typo3.undefined', 'typo3.version == "14.3.13"',
    'typo3.branch ~ "!"', 'typo3?.branch',

    // date variable (DateTimeAspect)
    'date', 'date.get("timestamp")', 'date.get("iso")', 'date.get("timezone")', 'date.get("full")',
    'date.get("accessTime")', 'date.get("unknown")', 'date.get()', 'date.get(123)', 'date.get(null)',
    'date.getDateTime()', 'date.getDateTime().format("Y-m-d H:i:s")', 'date.getDateTime().format("c T e")',
    'date.getDateTime().format(42)', 'date.getDateTime().format()', 'date.getDateTime().getTimestamp()',
    'date.getDateTime().getOffset()', 'date.getDateTime().getTimezone().getName()',
    'date.get("full") === date.getDateTime()', 'date.get("timestamp") > 1000', 'date.getDate()',
    'date.get("accessTime") <= date.get("timestamp")',

    // features
    'features', 'features.isFeatureEnabled("oracle.enabled")', 'features.isFeatureEnabled("oracle.disabled")',
    'features.isFeatureEnabled("oracle.truthy")', 'features.isFeatureEnabled("felogin.extbase")',
    'features.isFeatureEnabled("unknown")', 'features.isFeatureEnabled(1)', 'features.isFeatureEnabled(null)',
    'features.isFeatureEnabled()', 'features.isFeatureEnabled(["oracle.enabled"])',

    // context
    'context', 'context.hasAspect("date")', 'context.hasAspect("frontend.preview")', 'context.hasAspect("typoscript")',
    'context.getAspect("frontend.user").get("id")', 'context.getAspect("nope")', 'context.getAspect("date") === date',
    'context.getPropertyFromAspect("workspace", "id")', 'context.getPropertyFromAspect("workspace", "nope", "default")',
    'context.getPropertyFromAspect("workspace", "nope")', 'context.getPropertyFromAspect("nope", "id")',
    'context.getPropertyFromAspect("frontend.user", "groupIds")', 'context.getPropertyFromAspect("date", "timestamp")',
    'context.getAspect("language").get("id")', 'context.getAspect("language").get("contentId")',
    'context.getAspect("language").get("fallbackChain")', 'context.getAspect("language").get("overlayType")',
    'context.getAspect("language").get("legacyLanguageMode")', 'context.getAspect("language").get("legacyOverlayType")',
    'context.getAspect("language").get("nope")', 'context.getAspect("language").getId()', 'context.getAspect("language").getContentId()',
    'context.getAspect("language").doOverlays()', 'context.getAspect("language").getOverlayType()',
    'context.getAspect("language").getFallbackChain()', 'context.getAspect("language").getLegacyLanguageMode()',
    'context.getAspect("language").getLegacyOverlayType()',
    'context.getAspect("visibility").get("includeHiddenPages")', 'context.getAspect("visibility").get("includeHiddenContent")',
    'context.getAspect("visibility").get("includeDeletedRecords")', 'context.getAspect("visibility").get("includeScheduledRecords")',
    'context.getAspect("visibility").get("nope")', 'context.getAspect("visibility").includeHidden()',
    'context.getAspect("visibility").includeHiddenPages()', 'context.getAspect("visibility").includeHiddenContent()',
    'context.getAspect("visibility").includeScheduledRecords()', 'context.getAspect("visibility").includeDeletedRecords()',
    'context.getAspect("backend.user").isAdmin()', 'context.getAspect("backend.user").isLoggedIn()',
    'context.getAspect("backend.user").getGroupIds()', 'context.getAspect("backend.user").getGroupNames()',
    'context.getAspect("backend.user").get("username")', 'context.getAspect("backend.user").get("isAdmin")',
    'context.getAspect("backend.user").get("groupNames")', 'context.getAspect("backend.user").get("nope")',
    'context.getAspect("backend.user").isUserOrGroupSet()', 'context.getAspect("frontend.user").get("username")',
    'context.getAspect("frontend.user").get("groupIds")', 'context.getAspect("frontend.user").getGroupNames()',
    'context.getAspect("frontend.user").isUserOrGroupSet()', 'context.getAspect("workspace").isLive()',
    'context.getAspect("workspace").getId()', 'context.getAspect("workspace").get("isOffline")',
    'context.getAspect("workspace").get("nope")', 'context.getAspect("date").get("iso")',
    'context.getAspect()', 'context.getAspect(1)',

    // frontend, backend, workspace
    'frontend', 'frontend.user', 'frontend.user.isLoggedIn', '!frontend.user.isLoggedIn', 'frontend.user.userId',
    'frontend.user.userGroupList', 'frontend.user.userGroupIds', '11 in frontend.user.userGroupIds',
    '1 in frontend.user.userGroupIds || 11 in frontend.user.userGroupIds', '4 in frontend.user.userGroupIds',
    'frontend.user.userId == 13', 'frontend.user.userId in [1,13]', 'frontend.user.userId in [1,5,7]',
    'frontend.user.userGroupIds !== [0, -1]', 'frontend.user.userGroupIds === [0, -1]', 'frontend.user.nope',
    'backend', 'backend.user', 'backend.user.isAdmin', 'backend.user.isLoggedIn', 'backend.user.userId',
    'backend.user.userGroupList', 'backend.user.userGroupIds', '2 in backend.user.userGroupIds',
    'workspace', 'workspace.workspaceId', 'workspace.isLive', 'workspace.isOffline', 'workspace.workspaceId === 3',
    'workspace.workspaceId == 0',

    // tree and page
    'tree', 'tree.level', 'tree.rootLine', 'tree.fullRootLine', 'tree.rootLineIds', 'tree.rootLineParentIds',
    'tree.pagelayout', 'tree.level == 0', 'tree.level == 1', 'tree.level == -1', 'tree.level > 2',
    'tree.rootLine[0]["title"]', 'tree.rootLine[1]["uid"] ?? "none"', 'tree.fullRootLine[0]["uid"] ?? "none"',
    '3 in tree.rootLineIds', '6 in tree.rootLineIds', '88 in tree.rootLineIds', '1 in tree.rootLineParentIds',
    '30 in tree.rootLineParentIds', 'tree.pagelayout == "pagets__default"', 'tree.pagelayout == "pagets__extra"',
    'tree.pagelayout == "pagets__inherit"', 'tree.pagelayout == "none"', 'tree.pagelayout == "default"',
    'tree.pagelayout == 2', 'tree.pagelayout === null',
    'page', 'page["uid"]', 'page["title"]', 'page["backend_layout"]', 'page["nav_title"]', 'page["nope"]',
    'page.uid', 'page["uid"] == 1', 'page["uid"] == 4', 'page["uid"] in 18..45', 'page["uid"] in 1..5',
    'page["doktype"] == 254', 'page["is_siteroot"] == 1', 'page ? "set" : "unset"',

    // site()
    'site', 'site("identifier")', 'site("base")', 'site("rootPageId")', 'site("languages")', 'site("sets")',
    'site("allLanguages")', 'site("defaultLanguage")', 'site("configuration")', 'site("rawConfiguration")',
    'site("settings")', 'site("typoScript")', 'site("tSconfig")', 'site("router")', 'site("languageById")',
    'site("errorHandler")', 'site("attribute")', 'site("availableLanguages")', 'site("languageService")',
    'site("nonexistent")', 'site(" identifier ")', 'site("IDENTIFIER")', 'site("")', 'site(1)', 'site(null)', 'site()',
    'site("identifier") == "main"', 'site("identifier") == "someIdentifier"', 'site("base") == "https://main.example/"',
    'site("base").getHost()', 'site("base") === site("base")', 'site("rootPageId") == 1',
    'traverse(site("configuration"), "settings/oracle/answer")', 'traverse(site("configuration"), "settings/some/setting") == "someValue"',
    'site("configuration")["websiteTitle"]', 'site("configuration")["customAttribute"] ?? "none"',
    'site.getIdentifier()', 'site.getBase()', 'site.getBase().getScheme()', 'site.getRootPageId()',
    'site.getLanguageById(1)', 'site.getLanguageById(1).getTitle()', 'site.getLanguageById(99)', 'site.getLanguageById("1")',
    'site.getLanguageById("one")', 'site.getLanguageById()', 'site.getLanguages()', 'site.getAllLanguages()',
    'site.getDefaultLanguage()', 'site.getDefaultLanguage() === siteLanguage', 'site.getSets()',
    'site.getAttribute("websiteTitle")', 'site.getAttribute("customAttribute")', 'site.getAttribute("nope")',
    'site.getAttribute()', 'site.getSettings()', 'site.getSettings().get("oracle.answer")', 'site.getSettings().get("oracle")',
    'site.getSettings().get("nope", "fallback")', 'site.getSettings().get("nope")', 'site.getSettings().has("oracle")',
    'site.getSettings().has("oracle.answer")', 'site.getSettings().has("nope")', 'site.getSettings().getAll()',
    'site.getSettings().getAllFlat()', 'site.getSettings().getMap()', 'site.getSettings().isEmpty()',
    'site.getSettings().getIdentifiers()', 'site.getSettings().jsonSerialize()', 'site.isTypoScriptRoot()',
    'site.getTypoScript()', 'site.getTSconfig()', 'site.getConfiguration()["rootPageId"]', 'site.getRawConfiguration()["base"]',
    'site.getErrorHandler(500)', 'site.getErrorHandler()', 'site.getRouter()',

    // siteLanguage() and locale()
    'siteLanguage', 'siteLanguage("languageId")', 'siteLanguage("locale")', 'siteLanguage("base")', 'siteLanguage("title")',
    'siteLanguage("navigationTitle")', 'siteLanguage("websiteTitle")', 'siteLanguage("flagIdentifier")',
    'siteLanguage("typo3Language")', 'siteLanguage("hreflang")', 'siteLanguage("fallbackType")',
    'siteLanguage("fallbackLanguageIds")', 'siteLanguage("configuration")', 'siteLanguage("nope")', 'siteLanguage(1)',
    'siteLanguage()', 'siteLanguage(" title")', 'siteLanguage("locale") == "de_CH.UTF-8"', 'siteLanguage("locale") == "de-DE"',
    'siteLanguage("locale") == "en-US"', 'siteLanguage("locale").getName()', 'siteLanguage("base") == "https://main.example/de/"',
    'siteLanguage("languageId") == 1', 'siteLanguage.getLanguageId()', 'siteLanguage.getLocale().getLanguageCode()',
    'siteLanguage.getLocale().getCountryCode()', 'siteLanguage.getLocale().getLanguageScriptCode()',
    'siteLanguage.getLocale().posixFormatted()', 'siteLanguage.getLocale().getPosixCodeSet()',
    'siteLanguage.getLocale().getDependencies()', 'siteLanguage.getLocale().hasResolvedDependencies()',
    'siteLanguage.getLocale().isRightToLeftLanguageDirection()', 'siteLanguage.isEnabled()', 'siteLanguage.enabled()',
    'siteLanguage.toArray()', 'siteLanguage.hasCustomTypo3Language()', 'siteLanguage.getHreflang(true)',
    'siteLanguage.getHreflang()', 'siteLanguage.getBase().getPath()', 'siteLanguage.getBase().getPort()',
    'siteLanguage.getBase().getAuthority()', 'siteLanguage.getBase().getQuery()', 'siteLanguage.getBase().getFragment()',
    'siteLanguage.getBase().getUserInfo()',
    'siteLanguage === site("defaultLanguage")', 'siteLanguage == site.getLanguageById(0)',
    'locale()', 'locale().getName()', 'locale().getName() == "en-US"', 'locale().getCountryCode() == "US"',
    'locale().isRightToLeftLanguageDirection()', 'locale() == "en-US"', 'locale() === siteLanguage("locale")',
    'locale() ~ ""', 'locale("ignored")',

    // request
    'request', 'request.getQueryParams()', 'request.getQueryParams()["foo"]', 'request.getQueryParams()["missing"] ?? "none"',
    'traverse(request.getQueryParams(), "tx_news_pi1/news")', 'traverse(request.getQueryParams(), "tx_news_pi1/news") > 0',
    'traverse(request.getQueryParams(), "nested/a/b")', 'request.getParsedBody()', 'traverse(request.getParsedBody(), "form/field")',
    'traverse(request.getParsedBody(), "testAbsRefPrefix") == "auto"', 'request.getHeaders()', 'request.getHeaders()["host"]',
    'request.getHeaders()["Accept-Language"] ?? "none"', 'request.getHeader("Accept")', 'request.getCookieParams()',
    'request.getCookieParams()["consent"] == "yes"', 'request.getUri()', 'request.getRequestHost() == "development.my.site"',
    'request.getSite()', 'request.getSite() === site', 'request.getSiteLanguage()', 'request.getSiteLanguage() === siteLanguage',
    'request.getSiteLanguage()?.getLanguageId()', 'request.getNormalizedParams()', 'request.getNormalizedParams().getHttpHost()',
    'request.getNormalizedParams().isHttps()', 'request.getNormalizedParams().isHttps() == false',
    'request.getNormalizedParams().getRequestHost()', 'request.getNormalizedParams().getRequestHostOnly()',
    'request.getNormalizedParams().getRequestPort()', 'request.getNormalizedParams().getScriptName()',
    'request.getNormalizedParams().getRequestUri()', 'request.getNormalizedParams().getRequestUrl()',
    'request.getNormalizedParams().getRequestScript()', 'request.getNormalizedParams().getRequestDir()',
    'request.getNormalizedParams().isBehindReverseProxy()', 'request.getNormalizedParams().getRemoteAddress()',
    'request.getNormalizedParams().getScriptFilename()', 'request.getNormalizedParams().getDocumentRoot()',
    'request.getNormalizedParams().getSiteUrl()', 'request.getNormalizedParams().getSitePath()',
    'request.getNormalizedParams().getSiteScript()', 'request.getNormalizedParams().getPathInfo()',
    'request.getNormalizedParams().getHttpReferer()', 'request.getNormalizedParams().getHttpUserAgent()',
    'request.getNormalizedParams().getHttpAcceptEncoding()', 'request.getNormalizedParams().getHttpAcceptLanguage()',
    'request.getNormalizedParams().getRemoteHost()', 'request.getNormalizedParams().getQueryString()',
    'request.getNormalizedParams().getHttpHost() == "typo3.org"', 'request.getNormalizedParams()?.getHttpHost()',
    'like(request.getNormalizedParams().getHttpHost(), "*.devbox.local")', 'like(request.getNormalizedParams().getHttpHost(), "*.example")',
    'request.getPageArguments()', 'request.getPageArguments().getPageId()', 'request.getPageArguments().getPageType()',
    'request.getPageArguments().get("foo_id")', 'request.getPageArguments().get("foo_id") > 0', 'request.getPageArguments().get("nope")',
    'request.getPageArguments().getArguments()', 'request.getPageArguments().getRouteArguments()',
    'request.getPageArguments().getStaticArguments()', 'request.getPageArguments().getDynamicArguments()',
    'request.getPageArguments().getQueryArguments()', 'request.getPageArguments().areDirty()',
    'request.getPageArguments().offsetGet("pageId")', 'request.getPageArguments().offsetGet("pageType")',
    'request.getPageArguments().offsetGet("foo_id")', 'request.getPageArguments().offsetExists("pageType")',
    'request.getPageArguments().offsetExists("foo_id")', 'request.getPageArguments().offsetExists("nope")',
    'request?.getPageArguments()?.getPageId() == 42', 'request.getPageArguments()?.getPageType() == 13',
    'request.getFrontendUser()', 'request.getFrontendUser()?.getSessionData("basket")', 'request.getFrontendUser()?.user',
    'request.getFrontendUser()?.user["username"]',

    // ip()
    'ip("127.0.0.1")', 'ip("127.0.0.*")', 'ip("127.*")', 'ip("10.0.0.0/8")', 'ip("127.0.0.0/8")', 'ip("devIP")', 'ip("*")',
    'ip("")', 'ip(" ")', 'ip("::1")', 'ip("2001:db8::/32")', 'ip("2001:db8::42")', 'ip("2001:0db8:0000:0000:0000:0000:0000:0042")',
    'ip("2001:db8::/0")', 'ip("2001:db8:0:0:0:0:0:40/122")', 'ip("2001:db8::4f/125")', 'ip("192.168.1.1, 127.*.*.*")',
    'ip("127.0.0.1/33")', 'ip("127.0.0.1/-8")', 'ip("127.0.0.1/24abc")', 'ip("127.0.0.1/0")', 'ip("127.0.0.1.5")',
    'ip("127.0.0")', 'ip("2001:db8::*")', 'ip("devIp")', 'ip(1)', 'ip(null)', 'ip()', 'ip(["127.0.0.1"])',

    // compatVersion()
    'compatVersion("14.3")', 'compatVersion("14.3.13")', 'compatVersion("14.3.14")', 'compatVersion("15.0")', 'compatVersion("13")',
    'compatVersion("14")', 'compatVersion("14.4")', 'compatVersion(14.3)', 'compatVersion(14)', 'compatVersion("abc")',
    'compatVersion("")', 'compatVersion(null)', 'compatVersion(true)', 'compatVersion("14.03")', 'compatVersion("1e3")',
    'compatVersion("14.3.0.1")', 'compatVersion("99999999999999999999")', 'compatVersion("12.4.0")', 'compatVersion()',
    'compatVersion([1])', 'compatVersion(site)',

    // like()
    'like("foobar", "foo*")', 'like("foobar", "f?obar")', 'like("foobar", "/^foo/")', 'like("foo.bar", "foo.bar")',
    'like("fooXbar", "foo.bar")', 'like("foo", "")', 'like("", "")', 'like("0", "0")', 'like("abc", "0")',
    'like(123, "1*")', 'like(null, "")', 'like("a\nb", "a*")', 'like("foobar", "/[/")', 'like("foo/bar", "foo/*")',
    'like("FOO", "foo")', 'like("foo", "/FOO/i")', 'like(applicationContext, "Test*")', 'like(true, "1")',
    'like("a+b", "a+b")', 'like("a(b", "a(*")', 'like("foo", "/foo/\n")', 'like()', 'like("a")', 'like([1], "Array")',
    'like(site, "x")',

    // getenv()
    'getenv("RUST_ORACLE_CONDITION")', 'getenv("RUST_ORACLE_CONDITION") == "fromEnvironment"', 'getenv("RUST_ORACLE_UNSET")',
    'getenv("")', 'getenv(123)', 'getenv(true)', 'getenv("RUST_ORACLE_CONDITION", true)', 'getenv("RUST_ORACLE_CONDITION", "x")',
    'getenv([])', 'getenv("RUST_ORACLE_CONDITION", [])', 'getenv("A", "B", "C")', 'getenv(site)',

    // date()
    'date("Y")', 'date("Y-m-d H:i:s")', 'date("c")', 'date("U")', 'date("e T P O Z p")', 'date("D, d M Y")',
    'date("l jS \\\\o\\\\f F Y h:i:s A")', 'date("N z t L o W y n j G g a B u v I")', 'date("r")', 'date("X x")',
    'date("")', 'date("\\\\")', 'date(1)', 'date(null)', 'date()', 'date("j") > 0', 'date("G") >= 0 and date("G") < 24',
    'date("Y") >= 2000', 'date("w") in [0, 6]',

    // feature()
    'feature("oracle.enabled")', 'feature("oracle.disabled")', 'feature("oracle.truthy")', 'feature("felogin.extbase")',
    'feature("TypoScript.strictSyntax")', 'feature("TypoScript.strictSyntax") === false', 'feature("unknown")',
    'feature(1)', 'feature(null)', 'feature()',

    // traverse()
    'traverse(page, "uid")', 'traverse(page, "uid") == 5', 'traverse(page, "is_siteroot") != "1"', 'traverse(page, "nope")',
    'traverse(page, "")', 'traverse("string", "a")', 'traverse(page, 1)', 'traverse(tree.rootLine, "0/uid")',
    'traverse(site("configuration"), "settings/oracle/list/1")', 'traverse(site("configuration"), "languages/0/title")',
    'traverse({"a": {"b/c": 1}}, "a/\"b/c\"")', 'traverse({"a": {"": 1}}, "a/")', 'traverse({"a": [1, 2]}, "a/1")',
    'traverse({"1": "x"}, "1")', 'traverse({"a": null}, "a")', 'traverse([[1]], "0/0")', 'traverse({"a": {"b": "c"}}, "a//b")',
    'traverse({"a": {"b": "c"}}, "a/b/c")', 'traverse({"a b": 1}, " a b")', 'traverse({"a": {"b": 2}}, "\"a\"/b")',
    'traverse({"a\"x": 3}, "a\"x")', 'traverse({"a": 4}, "\"a")', 'traverse({"ab": 5}, "\"a\"b")', 'traverse({"a": 6}, "a\n")',
    'traverse({"x": {"y": 7}}, "x/y/")', 'traverse({"0": 8}, "00")', 'traverse({"-1": 9}, "-1")', 'traverse([], "a")',
    'traverse()', 'traverse(page)', 'traverse(null, "a")',

    // session()
    'session("basket")', 'session("basket|total")', 'session("basket|items|a")', 'session("basket|missing")', 'session("missing")',
    'session("scalar")', 'session("scalar|x")', 'session("object|prop")', 'session("object|nope")', 'session("")', 'session("|")',
    'session(1)', 'session(null)', 'session()',

    // documentation examples
    'site("identifier") == "someIdentifier"', 'siteLanguage("locale") == "de_CH.UTF-8"',
    'request.getPageArguments().get("foo_id") > 0', 'request.getNormalizedParams().isHttps()',
    'traverse(request.getQueryParams(), "tx_news_pi1/news") > 0', 'applicationContext == "Production" && userId == 15',
    'getFormValue("name")', 'getFormValue("missing", "default")', 'getFormValue()', 'getRootFormProperty("renderingOptions")',
    'stepIdentifier', 'stepType == "Page"', 'formValues["age"] > 18', 'contentObject', 'var1 + var2', 'var1 < contextVar',
    'contextVar > var2', 'var1 < var2', 'var2 < var1', 'varArray', 'varTrue', 'varFalse', 'varTrue != varFalse',
    'varTrue < varFalse', 'var1 + var2 + contextVar3', 'custom', 'custom["nested"]["value"]',
];

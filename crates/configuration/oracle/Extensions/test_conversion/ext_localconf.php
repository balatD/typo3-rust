<?php

declare(strict_types=1);

use TYPO3\CMS\Core\Configuration\ExtensionConfiguration;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Extbase\Utility\ExtensionUtility;
use TYPO3Tests\TestConversion\Settings;
use TYPO3Tests\TestConversion\State;

defined('TYPO3') || die('Access denied.');

call_user_func(static function (string $extensionKey, string $vendor = 'TYPO3Tests'): void {
    $controller = $vendor . '\\TestConversion\\Controller\\ItemController';
    ExtensionUtility::configurePlugin(
        extensionName: str_replace('_', ' ', $extensionKey),
        pluginName: 'List',
        controllerActions: [$controller => 'list, show'],
        nonCacheableControllerActions: [$controller => ['show']],
    );
    ExtensionManagementUtility::addTypoScriptSetup("@import 'EXT:$extensionKey/Configuration/setup.typoscript'", includeInSiteSets: false);
    ExtensionManagementUtility::addTypoScript($extensionKey, 'constants', 'a = 1');
    ExtensionManagementUtility::addTypoScript($extensionKey, 'setup', 'b = 1', 43);
    foreach (['pages', 'tt_content'] as $index => $table) {
        $GLOBALS['TYPO3_CONF_VARS']['EXTCONF'][$extensionKey]['tables'][$table] = $index + 1;
        $GLOBALS['TYPO3_CONF_VARS']['EXTCONF'][$extensionKey]['list'][] = sprintf('%s-%02d', $table, $index);
    }
}, 'test_conversion');

$register = function (int $timestamp, string $class): void {
    $GLOBALS['TYPO3_CONF_VARS']['SYS']['formEngine']['nodeRegistry'][$timestamp] = ['nodeName' => 'own', 'priority' => 40, 'class' => $class];
};
$register(1700000001, Settings::class);
unset($register);

// Assignments of all kinds
$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['constants'] = [Settings::TABLE, State::Public, State::Draft->value, State::Public->name, Settings::RATIO, LF, PHP_INT_MAX];
$GLOBALS['TYPO3_CONF_VARS']['SYS']['sitename'] .= ' (' . 5 . ')';
$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['text'] .= 7;
$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['first'] ??= 'set';
$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['first'] ??= 'not set';
$GLOBALS['TYPO3_CONF_VARS']['MAIL'] = array_replace_recursive($GLOBALS['TYPO3_CONF_VARS']['MAIL'], ['transport' => 'null'], ['layoutRootPaths' => [700 => 'EXT:test_conversion/']]);
unset($GLOBALS['TYPO3_CONF_VARS']['FE']['eID_include']['dumpFile'], $GLOBALS['TYPO3_CONF_VARS']['missing']['x']);

// A variable with parts that are only known later
$options = ['name' => $GLOBALS['TYPO3_CONF_VARS']['BE']['passwordPolicy'] ?? 'none', 'fixed' => [1, 2]];
$options['fixed'][] = 3;
$options['more']['deep'] = 'x';
$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['options'] = $options;

// Conditions
if (ExtensionManagementUtility::isLoaded('seo') && !empty($GLOBALS['TYPO3_CONF_VARS']['BE']['debug'])) {
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['branch'][] = 'seo and debug';
    $GLOBALS['TYPO3_CONF_VARS']['BE']['debug'] = false;
} elseif (ExtensionManagementUtility::isLoaded('form') || (bool)($GLOBALS['TYPO3_CONF_VARS']['FE']['debug'] ?? false)) {
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['branch'][] = 'form or debug';
} else {
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['branch'][] = 'neither';
    $GLOBALS['TYPO3_CONF_VARS']['BE']['debug'] = false;
}
if (!isset($GLOBALS['TYPO3_CONF_VARS']['SYS']['caching']['cacheConfigurations']['test'], $GLOBALS['TYPO3_CONF_VARS']['SYS']['sitename'])) {
    $GLOBALS['TYPO3_CONF_VARS']['SYS']['caching']['cacheConfigurations']['test'] = [];
}
if (!is_array($GLOBALS['TYPO3_CONF_VARS']['SYS']['caching']['cacheConfigurations']['other'] ?? null)) {
    $GLOBALS['TYPO3_CONF_VARS']['SYS']['caching']['cacheConfigurations']['other'] = ['groups' => ['all']];
}
if (empty($GLOBALS['TYPO3_CONF_VARS']['RTE']['Presets']['test'])) {
    $GLOBALS['TYPO3_CONF_VARS']['RTE']['Presets']['test'] = 'EXT:test_conversion/Preset.yaml';
}
if (empty($GLOBALS['TYPO3_CONF_VARS']['BE']['passwordPolicy'])) {
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['first'] = 'no policy';
}
if (Environment::getContext()->isTesting()) {
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['context'] = 'testing';
}
if (Environment::getContext()->isProduction()) {
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['context'] = 'production';
}
$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['env'] = [getenv('TEST_CONVERSION'), getenv('TEST_CONVERSION_MISSING')];
$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['choice'] = [
    getenv('TEST_CONVERSION') ? 'yes' : 'no',
    $GLOBALS['TYPO3_CONF_VARS']['BE']['passwordPolicy'] ?: 'no policy',
    ($GLOBALS['TYPO3_CONF_VARS']['BE']['missing'] ?? '') ?: 'nothing',
    ExtensionManagementUtility::isLoaded('seo'),
    !ExtensionManagementUtility::isLoaded('seo'),
];
$name = GeneralUtility::makeInstance(ExtensionConfiguration::class)->get('test_conversion', 'view/name');
$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['name'] = $name;

if (!GeneralUtility::makeInstance(ExtensionConfiguration::class)->get('test_conversion', 'enabled')) {
    return;
}
$GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_conversion']['last'] = true;

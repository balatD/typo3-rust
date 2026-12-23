<?php

declare(strict_types=1);

use TYPO3\CMS\Extbase\Utility\ExtensionUtility;
use TYPO3\CMS\RustOracleExtbase\Controller\GuardedController;
use TYPO3\CMS\RustOracleExtbase\Controller\JsonController;
use TYPO3\CMS\RustOracleExtbase\Controller\OtherController;
use TYPO3\CMS\RustOracleExtbase\Controller\PluginController;
use TYPO3\CMS\RustOracleExtbase\Controller\PresetController;
use TYPO3Tests\ActionControllerArgumentTest\Controller\ArgumentTestController;
use TYPO3Tests\ActionControllerTest\Controller\AccessCheckController;
use TYPO3Tests\ActionControllerTest\Controller\TestController;

defined('TYPO3') or die();

$actions = [
    'list', 'info', 'uncached', 'forward', 'loop', 'redirect', 'redirectUri', 'status', 'header', 'failed', 'json',
    'flash', 'messages', 'translate', 'pages', 'blogs', 'form', 'fields', 'layout', 'withoutTemplate', 'assets', 'uris',
    'typed', 'exception', 'missingMethod',
];
ExtensionUtility::configurePlugin(
    'RustOracleExtbase',
    'Main',
    [PluginController::class => $actions, OtherController::class => ['index', 'info', 'guarded']],
    [PluginController::class => ['uncached', 'flash', 'messages', 'typed']],
);
ExtensionUtility::configurePlugin(
    'RustOracleExtbase',
    'Second',
    [OtherController::class => ['info', 'second'], PluginController::class => ['info']],
);
ExtensionUtility::configurePlugin(
    'RustOracleExtbase',
    'Guarded',
    [
        GuardedController::class => [
            'open', 'login', 'group', 'groupName', 'groups', 'callback', 'service', 'several', 'limited', 'limitedWithMessage',
        ],
    ],
    [GuardedController::class => ['limitedWithMessage']],
);
ExtensionUtility::configurePlugin('RustOracleExtbase', 'Json', [JsonController::class => ['values', 'named']]);
ExtensionUtility::configurePlugin(
    'ActionControllerTest',
    'Pi1',
    [
        TestController::class => ['qux', 'foo', 'bar', 'baz', 'validateModel', 'testRateLimit'],
        AccessCheckController::class => [
            'feUserRequired', 'feGroupUidRequired', 'feGroupNameRequired', 'oneOfMultipleFeGroupsRequired',
            'authorizationWithSimpleCallback', 'authorizationWithCustomServiceClassCallback',
        ],
    ],
);
$argumentActions = [
    PresetController::class => ['model', 'dto'],
    ArgumentTestController::class => ['inputPresetDto', 'validateDto', 'inputPresetModel', 'validateModel'],
];
ExtensionUtility::configurePlugin('ActionControllerArgumentTest', 'Pi1', $argumentActions, $argumentActions);

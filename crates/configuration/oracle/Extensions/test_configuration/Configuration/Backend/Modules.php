<?php

return [
    // No access: only administrators, and the parent "content"
    'test_extbase' => [
        'extensionName' => 'test_configuration',
        'path' => '/module/test/extbase',
        'controllerActions' => [
            'Vendor\\Test\\Controller\\FirstController' => ['list', 'show'],
            'Vendor\\Test\\Controller\\Sub\\SecondController' => 'index, edit',
        ],
        'routeOptions' => ['sudoMode' => ['group' => 'test', 'lifetime' => 'medium']],
    ],
    'test_module' => [
        'parent' => 'test_main',
        'access' => 'user',
        'position' => ['bottom'],
        'aliases' => ['test_alias'],
        'routeOptions' => ['access' => 'public', 'nested' => ['a' => 1, 'b' => 2]],
        'routes' => [
            'delete' => ['path' => '/really//delete/', 'methods' => ['post', 'DELETE'], 'target' => 'Vendor\\Test\\Module::delete', 'nested' => ['b' => 3]],
            '_default' => ['path' => '/ignored', 'methods' => ['GET'], 'target' => 'Vendor\\Test\\Module::run', 'access' => 'admin'],
            'list' => ['target' => 'Vendor\\Test\\Module::list'],
        ],
    ],
    'test_second' => [
        'parent' => 'test_main',
        'position' => ['top'],
        'path' => 'module/second/{id<\d+>?0}/',
        'routes' => [
            '_default' => ['target' => 'Vendor\\Test\\Second::run', 'requirements' => ['id' => '\d{1,3}']],
            // Requirements in the options have no effect here
            'detail' => ['path' => '/detail/{key<[a-z]+>?x}', 'requirements' => ['key' => '\d+'], 'target' => 'Vendor\\Test\\Second::detail'],
        ],
    ],
    // A main module has no route
    'test_main' => ['position' => ['after' => 'content'], 'labels' => 'test.main'],
    // The route of the first sub module
    'test_group' => ['parent' => 'content', 'position' => ['before' => 'web_layout'], 'access' => 'admin'],
    'test_group_b' => ['parent' => 'test_group', 'position' => ['after' => 'test_group_a'], 'routes' => ['_default' => ['target' => 'Vendor\\Test\\B::run']]],
    'test_group_a' => ['parent' => 'test_group', 'access' => 'user', 'routes' => ['_default' => ['target' => 'Vendor\\Test\\A::run'], 'more' => ['target' => 'Vendor\\Test\\A::more']]],
    'test_overview' => ['parent' => 'content', 'showSubmoduleOverview' => true, 'access' => 'user', 'routeOptions' => ['target' => 'overwritten']],
    'test_overview_a' => ['parent' => 'test_overview', 'routes' => ['_default' => ['target' => 'Vendor\\Test\\Overview::run']]],
    // Its only sub module takes its place
    'test_promoting' => ['appearance' => ['promotesSingleSubmoduleToStandalone' => true], 'aliases' => ['test_promoting_alias'], 'position' => ['before' => 'content']],
    'test_promoted' => ['parent' => 'test_promoting', 'routes' => ['_default' => ['target' => 'Vendor\\Test\\Promoted::run']]],
    'test_standalone' => ['standalone' => true, 'routes' => ['_default' => ['target' => 'Vendor\\Test\\Standalone::run']]],
];

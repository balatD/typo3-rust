<?php

declare(strict_types=1);

use TYPO3\CMS\RustOracleExtbase\Controller\Backend\ModuleController;
use TYPO3\CMS\RustOracleExtbase\Controller\SecondController;

return [
    'oracle_extbase' => [
        'parent' => 'content',
        'access' => 'user',
        'iconIdentifier' => 'module-list',
        'labels' => ['title' => 'Extbase module', 'description' => '', 'shortDescription' => ''],
        'path' => '/module/oracle/extbase',
        'extensionName' => 'rust_oracle_extbase',
        'controllerActions' => [
            ModuleController::class => [
                'index', 'plain', 'info', 'uris', 'flash', 'messages', 'redirect', 'forward', 'status', 'failed', 'json',
                'guarded', 'limited', 'form', 'exception', 'newFile', 'createFile',
            ],
            SecondController::class => 'index, show',
        ],
    ],
    'oracle_admin' => [
        'parent' => 'content',
        'access' => 'admin',
        'iconIdentifier' => 'module-list',
        'labels' => ['title' => 'Extbase module for administrators', 'description' => '', 'shortDescription' => ''],
        'path' => '/module/oracle/admin',
        'extensionName' => 'RustOracleExtbase',
        'controllerActions' => [
            SecondController::class => ['show'],
        ],
    ],
];

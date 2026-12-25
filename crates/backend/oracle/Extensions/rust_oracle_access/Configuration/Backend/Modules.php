<?php

use TYPO3\CMS\RustOracleAccess\PageController;

return [
    'access_module' => [
        'parent' => 'content',
        'access' => 'user',
        'path' => '/module/access',
        'labels' => ['title' => 'Access module'],
        'aliases' => ['access_module_alias'],
        'routes' => [
            '_default' => ['target' => PageController::class . '::listAction'],
            'detail' => ['path' => '/detail/{item<\d+>}', 'target' => PageController::class . '::infoAction', 'methods' => ['GET']],
        ],
    ],
    'access_admin' => [
        'parent' => 'content',
        'access' => 'admin',
        'path' => '/module/access-admin',
        'labels' => ['title' => 'Access module of administrators'],
        'routes' => ['_default' => ['target' => PageController::class . '::infoAction']],
    ],
];

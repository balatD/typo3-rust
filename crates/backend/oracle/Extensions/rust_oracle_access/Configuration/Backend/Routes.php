<?php

use TYPO3\CMS\Backend\Security\SudoMode\Access\AccessLifetime;
use TYPO3\CMS\RustOracleAccess\InvokableTarget;
use TYPO3\CMS\RustOracleAccess\PageController;

return [
    'access_list' => [
        'path' => '/access/list',
        'target' => PageController::class . '::listAction',
        'redirect' => ['enable' => true, 'parameters' => ['id' => true, 'filter' => ['name' => true]]],
        'aliases' => ['access_other_name'],
    ],
    'access_detail' => ['path' => '/access/detail/{item<\d+>}/{view?short}', 'target' => PageController::class . '::infoAction', 'parameters' => ['from' => 'route', 'view' => 'long']],
    'access_file' => ['path' => '/access/file/{name}.{format}', 'requirements' => ['name' => '[a-z.]+', 'format' => 'txt|json'], 'target' => PageController::class . '::infoAction'],
    'access_post' => ['path' => '/access/post', 'methods' => ['POST', 'put'], 'target' => PageController::class . '::infoAction', 'redirect' => ['enable' => true]],
    'access_invoke' => ['path' => '/access/invoke', 'target' => InvokableTarget::class],
    // Needs no token, but a login: only the paths of the login itself do without
    'access_public' => ['path' => '/access/public', 'access' => 'public', 'target' => PageController::class . '::infoAction'],
    'access_no_login' => ['path' => '/install.php', 'access' => 'public', 'target' => PageController::class . '::infoAction'],
    'access_admin_module' => ['path' => '/access/admin-module', 'inheritAccessFromModule' => 'site_configuration', 'target' => PageController::class . '::infoAction'],
    'access_user_module' => ['path' => '/access/user-module', 'inheritAccessFromModule' => 'records', 'target' => PageController::class . '::infoAction'],
    'access_unknown_module' => ['path' => '/access/unknown-module', 'inheritAccessFromModule' => 'unknown', 'target' => PageController::class . '::infoAction'],
    'access_sudo' => ['path' => '/access/sudo', 'sudoMode' => ['group' => 'oracle', 'lifetime' => AccessLifetime::veryShort], 'target' => PageController::class . '::infoAction'],
    'access_referrer' => ['path' => '/access/referrer', 'referrer' => 'required', 'target' => PageController::class . '::infoAction'],
    'access_refresh' => ['path' => '/access/refresh', 'referrer' => 'required,refresh-empty', 'target' => PageController::class . '::infoAction'],
    'access_error' => ['path' => '/access/error', 'target' => PageController::class . '::errorAction'],
];

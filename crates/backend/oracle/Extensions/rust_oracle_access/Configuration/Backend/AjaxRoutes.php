<?php

use TYPO3\CMS\RustOracleAccess\PageController;

return [
    'access_info' => ['path' => '/access/info', 'target' => PageController::class . '::infoAction'],
    'access_post' => ['path' => '/access/post', 'methods' => ['POST'], 'target' => PageController::class . '::infoAction'],
    'access_admin_module' => ['path' => '/access/admin-module', 'inheritAccessFromModule' => 'site_configuration', 'target' => PageController::class . '::infoAction'],
];

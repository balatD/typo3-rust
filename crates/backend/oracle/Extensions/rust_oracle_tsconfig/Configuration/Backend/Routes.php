<?php

use TYPO3\CMS\RustOracleTsconfig\UserController;

return [
    // Needs a login and no token
    'tsconfig_user' => ['path' => '/tsconfig/user', 'access' => 'public', 'target' => UserController::class . '::showAction'],
];

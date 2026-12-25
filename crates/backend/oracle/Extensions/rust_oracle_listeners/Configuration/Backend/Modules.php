<?php

use TYPO3\CMS\Core\Controller\ErrorPageController;

return [
    // A listener changes access and path
    'listeners_module' => [
        'parent' => 'content',
        'access' => 'user',
        'path' => '/module/listeners',
        'labels' => ['title' => 'Listeners'],
        'routes' => ['_default' => ['target' => ErrorPageController::class . '::errorAction']],
    ],
];

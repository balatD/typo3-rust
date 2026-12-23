<?php

declare(strict_types=1);

use TYPO3\CMS\Extbase\Utility\ExtensionUtility;

defined('TYPO3') or die();

// The controller is written in Rust, see src/lib.rs
ExtensionUtility::configurePlugin(
    '__Name__',
    'Items',
    ['Vendor\\__Name__\\Controller\\ItemController' => ['list', 'show']],
);

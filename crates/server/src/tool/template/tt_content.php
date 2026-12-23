<?php

declare(strict_types=1);

use TYPO3\CMS\Extbase\Utility\ExtensionUtility;

defined('TYPO3') or die();

ExtensionUtility::registerPlugin(
    '__Name__',
    'Items',
    'LLL:EXT:__key__/Resources/Private/Language/locallang.xlf:plugin',
);

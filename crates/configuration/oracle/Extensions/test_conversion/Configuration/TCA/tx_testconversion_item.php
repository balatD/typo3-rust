<?php

use TYPO3Tests\TestConversion\Settings;
use TYPO3Tests\TestConversion\State;

defined('TYPO3') or die();

$tab = '--div--;core.form.tabs:';
$columns = [
    'title' => ['label' => 'Title', 'config' => ['type' => 'input', 'eval' => 'trim,required']],
];
$columns['state'] = [
    'label' => 'State',
    'config' => ['type' => 'select', 'renderType' => 'selectSingle', 'items' => [['Draft', State::Draft->value], ['Public', State::Public]]],
];

return [
    'ctrl' => [
        'title' => Settings::TABLE,
        'label' => 'title',
        'cruser_id' => 'cruser_id',
        'searchFields' => 'title',
        'hideTable' => $GLOBALS['TYPO3_CONF_VARS']['BE']['debug'] ?? false,
    ],
    'columns' => $columns + [
        'policy' => ['label' => 'Policy', 'config' => ['type' => 'password', 'passwordPolicy' => $GLOBALS['TYPO3_CONF_VARS']['BE']['passwordPolicy'] ?? '']],
    ],
    'palettes' => ['main' => Settings::PALETTE],
    'types' => [['showitem' => $tab . 'general, --palette--;;main, ' . $tab . 'access, policy']],
];

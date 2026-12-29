<?php

declare(strict_types=1);

use B13\Container\Tca\ContainerConfiguration;
use B13\Container\Tca\Registry;
use TYPO3\CMS\Core\Utility\ExtensionManagementUtility;
use TYPO3\CMS\Core\Utility\GeneralUtility;

defined('TYPO3') or die();

(static function (): void {
    $label = 'LLL:EXT:site_package/Resources/Private/Language/locallang.xlf:';
    ExtensionManagementUtility::addTCAcolumns('tt_content', [
        'tx_sitepackage_link_text' => [
            'label' => $label . 'link_text',
            'config' => ['type' => 'input', 'size' => 30, 'max' => 80],
        ],
    ]);
    foreach (['teaser', 'cards', 'hero'] as $element) {
        ExtensionManagementUtility::addRecordType(
            [
                'label' => $label . $element,
                'description' => $label . $element . '.description',
                'value' => 'sitepackage_' . $element,
                'icon' => 'site-package-' . $element,
                'group' => 'default',
            ],
            '--palette--;;headers, bodytext, header_link, tx_sitepackage_link_text,'
        );
    }
})();

GeneralUtility::makeInstance(Registry::class)->configureContainer(
    new ContainerConfiguration('sitepackage_columns', 'Two columns', 'Content side by side', [
        [['name' => 'Left', 'colPos' => 201], ['name' => 'Right', 'colPos' => 202]],
    ])
);

<?php

declare(strict_types=1);

use TYPO3\CMS\Core\Configuration\ExtensionConfiguration;
use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Information\Typo3Version;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Core\Utility\VersionNumberUtility;

defined('TYPO3') or die();

(static function () {
    $configuration = GeneralUtility::makeInstance(ExtensionConfiguration::class);
    $settings = $configuration->get('test_reader');
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['name'] = $settings['name'];
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['view'] = $settings['view']['name'] ?? 'none';
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['missing'] = $settings['missing'] ?? 'none';
    if (empty($settings['nothing'])) {
        $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['conditions'][] = 'nothing';
    }
    if (isset($settings['view']['name'], $settings['missing'])) {
        $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['conditions'][] = 'both';
    }
    if ((bool)$configuration->get('test_reader', 'enabled') && $settings['name']) {
        $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['conditions'][] = 'enabled';
    }

    $version = new Typo3Version();
    if ($version->getMajorVersion() >= 13) {
        $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['versions'][] = 'at least 13';
    }
    if ((new Typo3Version())->getMajorVersion() < 14) {
        $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['versions'][] = 'old';
    }
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['versions'][] = GeneralUtility::makeInstance(Typo3Version::class)->getVersion();
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['versions'][] = [
        $version->getBranch(),
        $version->getMajorVersion() === 14 ? 'fourteen' : 'other',
        $version->getMajorVersion() == 14,
        $version->getMajorVersion() != 13,
        version_compare(VersionNumberUtility::getCurrentTypo3Version(), '14.0.0', '>='),
        version_compare(VersionNumberUtility::getCurrentTypo3Version(), '14.10', '<'),
        version_compare($version->getVersion(), '14.3', 'lt'),
        version_compare('14.3', '14.3.0', '=='),
        VersionNumberUtility::convertVersionNumberToInteger('14.3.13') > 14003000,
    ];

    $context = Environment::getContext();
    if ($context->isTesting()) {
        $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['context'] = 'testing';
    }
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['functions'] = [
        str_contains('abc', 'b'), str_starts_with('abc', 'b'), str_ends_with('abc', 'bc'),
        in_array('a', ['b', 'a'], true), in_array('1', [1, 2], true),
        array_key_exists('a', ['a' => null]),
    ];

    // Lists with a part that is only known later
    $hooks = ['test_reader-first' => 'Vendor\Reader\First', 'test_reader-second' => 'Vendor\Reader\Second', 'Vendor\Reader\Third'];
    $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processDatamapClass'] = array_merge(
        $hooks,
        $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processDatamapClass'] ?? []
    );
    $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processCmdmapClass'] = array_merge(
        $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php']['processCmdmapClass'] ?? [],
        $hooks,
        ['last']
    );
    $GLOBALS['TYPO3_CONF_VARS']['FE']['cacheHash']['excludedParameters'] = array_merge(
        $GLOBALS['TYPO3_CONF_VARS']['FE']['cacheHash']['excludedParameters'],
        ['^tx_reader']
    );
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['list'] = ['a' => 1, 5 => 'x'];
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['replaced'] = array_replace($GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['list'], ['a' => 2, 6 => 'y']);
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['sum'] = ['a' => 2, 6 => 'y'] + $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['list'];
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['list'] ??= ['unused'];
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['new'] ??= $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['list'] + ['b' => 3];
    $packages = GeneralUtility::makeInstance(PackageManager::class);
    if ($packages->isPackageActive('extbase') && !$packages->isPackageActive('content_defender')) {
        $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['packages'] = 'extbase';
    }
    $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS']['test_reader']['name'] = 'changed';
    $GLOBALS['TYPO3_CONF_VARS']['EXTCONF']['test_reader']['changed'] = $GLOBALS['TYPO3_CONF_VARS']['EXTENSIONS']['test_reader']['name'];
})();

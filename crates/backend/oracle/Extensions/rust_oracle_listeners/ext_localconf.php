<?php

use TYPO3\CMS\RustOracleListeners\DataHandlerHook;

defined('TYPO3') or die();

foreach (['processDatamapClass', 'processCmdmapClass', 'checkModifyAccessList'] as $list) {
    $GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['t3lib/class.t3lib_tcemain.php'][$list]['oracle'] = DataHandlerHook::class;
}

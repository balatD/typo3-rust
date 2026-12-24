<?php

declare(strict_types=1);

use TYPO3\CMS\Backend\Security\SudoMode\Access\AccessLifetime;

defined('TYPO3') or die();

// A grant for one change, a grant for one field of one record, and a group
$GLOBALS['TCA']['tt_content']['columns']['subheader']['authenticationContext'] = ['once' => true];
$GLOBALS['TCA']['tt_content']['columns']['header_link']['authenticationContext'] = ['lifetime' => AccessLifetime::short];
$GLOBALS['TCA']['tt_content']['columns']['rowDescription']['authenticationContext'] = ['group' => 'oracle'];

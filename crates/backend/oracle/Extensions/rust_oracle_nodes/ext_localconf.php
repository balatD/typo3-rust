<?php

use TYPO3Tests\RustOracleNodes\EmptyElement;
use TYPO3Tests\RustOracleNodes\ForbiddenInformation;
use TYPO3Tests\RustOracleNodes\Information;
use TYPO3Tests\RustOracleNodes\ReplacedElement;
use TYPO3Tests\RustOracleNodes\SummaryElement;

defined('TYPO3') or die();

$GLOBALS['TYPO3_CONF_VARS']['SYS']['formEngine']['nodeRegistry'] += [
    1700000001 => ['nodeName' => 'rustOracleSummary', 'priority' => 40, 'class' => SummaryElement::class],
    // The higher priority wins, in whatever order they are registered
    1700000002 => ['nodeName' => 'rustOracleEmpty', 'priority' => 60, 'class' => EmptyElement::class],
    1700000003 => ['nodeName' => 'rustOracleEmpty', 'priority' => 50, 'class' => SummaryElement::class],
    1700000004 => ['nodeName' => 'rustOracleInformation', 'priority' => 0, 'class' => Information::class],
    1700000005 => ['nodeName' => 'rustOracleForbidden', 'priority' => 100, 'class' => ForbiddenInformation::class],
    // An element of the core
    1700000006 => ['nodeName' => 'color', 'priority' => 10, 'class' => ReplacedElement::class],
];

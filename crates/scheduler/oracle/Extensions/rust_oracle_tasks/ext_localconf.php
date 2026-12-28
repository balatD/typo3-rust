<?php

defined('TYPO3') or die();

// The registration before TYPO3 14
$GLOBALS['TYPO3_CONF_VARS']['SC_OPTIONS']['scheduler']['tasks'][\TYPO3Tests\RustOracleTasks\Task\LegacyTask::class] = [
    'extension' => 'rust_oracle_tasks',
    'title' => 'Legacy task',
    'description' => 'Registered in SC_OPTIONS',
];

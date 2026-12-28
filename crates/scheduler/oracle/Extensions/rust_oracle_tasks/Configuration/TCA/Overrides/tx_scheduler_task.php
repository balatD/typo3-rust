<?php

defined('TYPO3') or die();

use TYPO3Tests\RustOracleTasks\Task\FailingTask;
use TYPO3Tests\RustOracleTasks\Task\NotingTask;
use TYPO3Tests\RustOracleTasks\Task\ProgressTask;

$showitem = '--div--;core.form.tabs:general, tasktype, task_group, description, %s, --div--;core.form.tabs:timing, --palette--;;execution, --div--;core.form.tabs:access, disable';
$GLOBALS['TCA']['tx_scheduler_task']['columns']['oracle_note'] = [
    'label' => 'Note',
    'config' => ['type' => 'input', 'default' => ''],
];
foreach ([NotingTask::class => ['Noting task', 'oracle_note'], FailingTask::class => ['Failing task', 'parameters'], ProgressTask::class => ['Task with progress', 'parameters']] as $class => [$label, $field]) {
    $GLOBALS['TCA']['tx_scheduler_task']['columns']['tasktype']['config']['items'][] = [
        'label' => $label, 'description' => 'About the ' . $label, 'value' => $class, 'icon' => 'mimetypes-x-tx_scheduler_task_group', 'group' => 'rust_oracle_tasks',
    ];
    $GLOBALS['TCA']['tx_scheduler_task']['types'][$class] = ['showitem' => sprintf($showitem, $field)];
}

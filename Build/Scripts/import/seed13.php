<?php

// Content of a project with TYPO3 13: pages, and a task of the scheduler as this version stores it.

declare(strict_types=1);

use TYPO3\CMS\Core\Core\Bootstrap;
use TYPO3\CMS\Core\Core\SystemEnvironmentBuilder;
use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Scheduler\Domain\Repository\SchedulerTaskRepository;
use TYPO3\CMS\Scheduler\Execution;
use TYPO3\CMS\Scheduler\Task\CachingFrameworkGarbageCollectionTask;

putenv('TYPO3_PATH_ROOT=/app/public');
$classLoader = require '/app/vendor/autoload.php';
SystemEnvironmentBuilder::run(0, SystemEnvironmentBuilder::REQUESTTYPE_CLI);
Bootstrap::init($classLoader);
$pool = GeneralUtility::makeInstance(ConnectionPool::class);
$pages = $pool->getConnectionForTable('pages');
foreach (['Products', 'Contact'] as $title) {
    $pages->insert('pages', ['pid' => 1, 'title' => $title, 'slug' => '/' . strtolower($title), 'doktype' => 1]);
}
$pool->getConnectionForTable('tt_content')->insert('tt_content', ['pid' => 1, 'CType' => 'text', 'header' => 'Hello from 13']);
$task = GeneralUtility::makeInstance(CachingFrameworkGarbageCollectionTask::class);
$task->selectedBackends = [];
$execution = new Execution();
$execution->setStart(1700000000);
$execution->setInterval(3600);
$task->setExecution($execution);
$task->setDescription('Old task');
GeneralUtility::makeInstance(SchedulerTaskRepository::class)->add($task);
echo "seeded\n";

<?php

declare(strict_types=1);

namespace TYPO3Tests\RustOracleTasks\Task;

use TYPO3\CMS\Core\Database\ConnectionPool;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Scheduler\Task\AbstractTask;

class FailingTask extends AbstractTask
{
    protected $way = 'false';

    public function execute(): bool
    {
        return match ($this->way) {
            'exception' => throw new \RuntimeException('It <b>failed</b>: "quoted" & über', 1748500000),
            'unexpected' => throw new \UnexpectedValueException('Unexpected', 1748500001),
            'silent' => throw new \RuntimeException('', 1748500002),
            'error' => throw new \TypeError('Wrong type'),
            'stopped' => $this->stop(),
            default => false,
        };
    }

    /**
     * Somebody stops the task while it runs.
     */
    private function stop(): bool
    {
        GeneralUtility::makeInstance(ConnectionPool::class)->getConnectionForTable('tx_scheduler_task')
            ->executeStatement("UPDATE tx_scheduler_task SET serialized_executions = '' WHERE uid = " . $this->taskUid);
        return false;
    }
}

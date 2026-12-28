<?php

declare(strict_types=1);

namespace TYPO3Tests\RustOracleTasks\Task;

use TYPO3\CMS\Core\Registry;
use TYPO3\CMS\Core\Utility\GeneralUtility;
use TYPO3\CMS\Scheduler\Task\AbstractTask;

/**
 * Notes that it ran, with a parameter in a column of its own and one in the JSON.
 */
class NotingTask extends AbstractTask
{
    protected $oracle_note = 'default';
    protected $times = 1;

    public function execute(): bool
    {
        $registry = GeneralUtility::makeInstance(Registry::class);
        $runs = $registry->get('rust_oracle_tasks', 'runs', []);
        $runs[] = [$this->taskUid, $this->oracle_note, $this->times, $this->disabled, $this->executionTime];
        $registry->set('rust_oracle_tasks', 'runs', $runs);
        return true;
    }

    public function getAdditionalInformation(): string
    {
        return $this->oracle_note === '' ? '' : 'note: ' . $this->oracle_note;
    }
}

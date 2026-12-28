<?php

declare(strict_types=1);

namespace TYPO3Tests\RustOracleTasks\Task;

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
            default => false,
        };
    }
}

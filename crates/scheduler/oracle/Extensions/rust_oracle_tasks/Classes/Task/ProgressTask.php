<?php

declare(strict_types=1);

namespace TYPO3Tests\RustOracleTasks\Task;

use TYPO3\CMS\Scheduler\ProgressProviderInterface;

class ProgressTask extends NotingTask implements ProgressProviderInterface
{
    public function getProgress(): float
    {
        return 33.33333;
    }
}

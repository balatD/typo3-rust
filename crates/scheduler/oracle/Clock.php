<?php

/*
 * The clock of the classes of the scheduler: the time of the request.
 */

declare(strict_types=1);

namespace TYPO3\CMS\Scheduler {
    function time(): int
    {
        return $GLOBALS['EXEC_TIME'];
    }
}

namespace TYPO3\CMS\Scheduler\Domain\Repository {
    function time(): int
    {
        return $GLOBALS['EXEC_TIME'];
    }
}

namespace TYPO3\CMS\Scheduler\CronCommand {
    function strtotime(string $text, ?int $base = null): int|false
    {
        return \strtotime($text, $base ?? $GLOBALS['EXEC_TIME']);
    }
}

namespace TYPO3\CMS\Scheduler\Service {
    function time(): int
    {
        return $GLOBALS['EXEC_TIME'];
    }
}

namespace TYPO3\CMS\Scheduler\Command {
    /**
     * Somebody presses CTRL+C at the second table.
     */
    function sleep(int $seconds): int
    {
        static $naps = 0;
        if (++$naps % 2 === 0) {
            throw new \RuntimeException('The watch is over', 1767000000);
        }
        return 0;
    }
}

namespace TYPO3\CMS\Scheduler\Task {
    function strtotime(string $text, ?int $base = null): int|false
    {
        return \strtotime($text, $base ?? $GLOBALS['EXEC_TIME']);
    }
}

namespace TYPO3\CMS\Core\Resource\Index {
    function time(): int
    {
        return $GLOBALS['EXEC_TIME'];
    }
}

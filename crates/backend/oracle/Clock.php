<?php

/*
 * The clock and the delays of the classes whose results depend on them: `time()` is the time of the
 * request, and nobody waits.
 */

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend {
    final class Clock
    {
        /** Microseconds the last request would have waited. */
        public static int $delay = 0;
    }
}

namespace TYPO3\CMS\Backend\Authentication {
    function time(): int
    {
        return $GLOBALS['EXEC_TIME'];
    }
}

namespace TYPO3\CMS\Backend\Controller {
    use TYPO3\CMS\RustOracle\Backend\Clock;

    function usleep(int $microseconds): void
    {
        Clock::$delay = $microseconds;
    }
}

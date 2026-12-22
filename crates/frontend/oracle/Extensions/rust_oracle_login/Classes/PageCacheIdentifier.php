<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleLogin;

use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Frontend\Event\BeforePageCacheIdentifierIsHashedEvent;

/**
 * Makes page cache identifiers independent of the directory of the test instance.
 */
final class PageCacheIdentifier
{
    #[AsEventListener('rust-oracle-page-cache-identifier')]
    public function __invoke(BeforePageCacheIdentifierIsHashedEvent $event): void
    {
        $event->setPageCacheIdentifierParameters(
            ['projectPath' => '/instance'] + $event->getPageCacheIdentifierParameters()
        );
    }
}

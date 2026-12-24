<?php

declare(strict_types=1);

namespace TYPO3Tests\TestConversion\EventListener;

use TYPO3\CMS\Core\Attribute\AsEventListener;
use TYPO3\CMS\Core\Configuration\Event\SiteConfigurationLoadedEvent;
use TYPO3Tests\TestConversion\Settings;

#[AsEventListener(identifier: 'test/invoked')]
#[AsEventListener('test/' . Settings::TABLE, SiteConfigurationLoadedEvent::class, 'loaded', after: 'a, b')]
final class InvokedListener extends AbstractListener
{
    public function loaded(object $event): void {}
}

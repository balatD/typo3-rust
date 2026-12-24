<?php

declare(strict_types=1);

namespace TYPO3Tests\TestConversion\EventListener;

use TYPO3\CMS\Core\Attribute as Attributes;
use TYPO3\CMS\Core\Domain\Access\RecordAccessGrantedEvent;
use TYPO3\CMS\Frontend\Event\AfterLinkIsGeneratedEvent;
use TYPO3\CMS\Frontend\Event\FilterMenuItemsEvent;

final class MethodListener
{
    #[Attributes\AsEventListener('test/access')]
    public function access(RecordAccessGrantedEvent $event): void {}

    #[Attributes\AsEventListener('test/union')]
    public function union(AfterLinkIsGeneratedEvent|FilterMenuItemsEvent $event): void {}

    #[\Deprecated]
    public function none(FilterMenuItemsEvent $event): void {}
}

<?php

declare(strict_types=1);

namespace TYPO3Tests\TestConversion\EventListener;

use Symfony\Component\DependencyInjection\Attribute\Autoconfigure;
use TYPO3\CMS\Core\Country\Event\BeforeCountriesEvaluatedEvent;

#[Autoconfigure(public: true, tags: [['event.listener' => ['identifier' => 'test/configured', 'method' => 'countries']], 'other.tag'])]
final class ConfiguredListener
{
    public function countries(BeforeCountriesEvaluatedEvent $event): void {}
}

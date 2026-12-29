<?php

declare(strict_types=1);

namespace Acme\SitePackage\DataProcessing;

use TYPO3\CMS\Frontend\ContentObject\ContentObjectRenderer;
use TYPO3\CMS\Frontend\ContentObject\DataProcessorInterface;

final class CardsProcessor implements DataProcessorInterface
{
    public function process(ContentObjectRenderer $cObj, array $contentObjectConfiguration, array $processorConfiguration, array $processedData): array
    {
        $processedData[$processorConfiguration['as'] ?? 'cards'] = explode("\n", strip_tags((string)$processedData['data']['bodytext']));
        return $processedData;
    }
}

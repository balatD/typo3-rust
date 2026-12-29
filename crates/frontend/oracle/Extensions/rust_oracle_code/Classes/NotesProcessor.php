<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleCode;

use TYPO3\CMS\Frontend\ContentObject\ContentObjectRenderer;
use TYPO3\CMS\Frontend\ContentObject\DataProcessorInterface;

/** Notes what a data processor gets. */
final class NotesProcessor implements DataProcessorInterface
{
    public function process(ContentObjectRenderer $cObj, array $contentObjectConfiguration, array $processorConfiguration, array $processedData): array
    {
        if (isset($processorConfiguration['if.']) && !$cObj->checkIf($processorConfiguration['if.'])) {
            return $processedData;
        }
        if (($processorConfiguration['fail'] ?? '') === '1') {
            throw new \RuntimeException('Oracle processor', 1766400001);
        }
        $processedData[(string)$cObj->stdWrapValue('as', $processorConfiguration, 'notes')] = [
            'text' => (string)$cObj->stdWrapValue('text', $processorConfiguration, 'none'),
            'record' => $cObj->getCurrentTable() . ':' . ($cObj->data['uid'] ?? 0),
            'known' => implode(',', array_filter(array_keys($processedData), is_string(...))),
            'object' => implode(',', array_keys($contentObjectConfiguration)),
            'own' => implode(',', array_keys($processorConfiguration)),
        ];
        return $processedData;
    }
}

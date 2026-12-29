<?php

declare(strict_types=1);

namespace Acme\SitePackage\ViewHelpers;

use TYPO3Fluid\Fluid\Core\ViewHelper\AbstractViewHelper;

final class ReadingTimeViewHelper extends AbstractViewHelper
{
    public function initializeArguments(): void
    {
        $this->registerArgument('text', 'string', 'The text', true);
    }

    public function render(): string
    {
        return (string)max(1, (int)ceil(str_word_count(strip_tags((string)$this->arguments['text'])) / 200));
    }
}

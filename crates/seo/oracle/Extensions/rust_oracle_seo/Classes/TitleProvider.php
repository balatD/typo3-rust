<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleSeo;

use Symfony\Component\DependencyInjection\Attribute\Autoconfigure;
use TYPO3\CMS\Core\PageTitle\AbstractPageTitleProvider;

/**
 * A title of the page for all but the pages without subtitle.
 */
#[Autoconfigure(public: true)]
final class TitleProvider extends AbstractPageTitleProvider
{
    public function getTitle(): string
    {
        $subtitle = (string)$this->request->getAttribute('frontend.page.information')->getPageRecord()['subtitle'];
        return $subtitle === '' ? '' : 'Provided <' . $subtitle . '>';
    }
}

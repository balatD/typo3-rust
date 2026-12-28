<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleSeo;

use Psr\Http\Message\ServerRequestInterface;
use TYPO3\CMS\Frontend\ContentObject\ContentObjectRenderer;
use TYPO3\CMS\Seo\XmlSitemap\AbstractXmlSitemapDataProvider;

/**
 * As many entries as `config.count` says, two on each page.
 */
final class SitemapProvider extends AbstractXmlSitemapDataProvider
{
    protected int $numberOfItemsPerPage = 2;

    public function __construct(ServerRequestInterface $request, string $key, array $config = [], ?ContentObjectRenderer $cObj = null)
    {
        parent::__construct($request, $key, $config, $cObj);
        for ($number = 1; $number <= (int)($config['count'] ?? 0); $number++) {
            $this->items[] = [
                'number' => $number,
                'lastMod' => 1700000000 + $number * 86400,
                'changefreq' => $number === 2 ? 'a<b' : '',
                'priority' => $number / 10,
            ];
        }
    }

    protected function defineUrl(array $data): array
    {
        $data['loc'] = $data['number'] === 4 ? '' : 'https://provided.example/' . $this->key . '?number=' . $data['number'] . '&a="<b>"';
        return $data;
    }
}

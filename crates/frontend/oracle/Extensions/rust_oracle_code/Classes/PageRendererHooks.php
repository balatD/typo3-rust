<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleCode;

/** Changes what is included, then what was rendered. */
final class PageRendererHooks
{
    public function before(array &$params): void
    {
        foreach (['cssLibs', 'cssFiles'] as $section) {
            $files = [];
            foreach ($params[$section] as $file => $settings) {
                if (str_contains($file, 'before.css')) {
                    $settings['file'] = str_replace('before.css', 'after.css', $settings['file']);
                    $settings['media'] = 'print';
                    $file = $settings['file'];
                }
                $files[$file] = $settings;
            }
            $params[$section] = $files;
        }
        $params['headerData'][] = '<!-- before: ' . count($params['jsFiles']) . ' ' . count($params['jsInline']) . ' ' . count($params['cssInline']) . ' -->';
        unset($params['jsFiles']['unused']);
    }

    public function after(array &$params): void
    {
        $params['cssFiles'] = str_replace('<link ', '<link data-oracle="1" ', $params['cssFiles']);
        $params['headerData'][] = '<!-- after: ' . strlen($params['cssLibs']) . ' ' . strlen($params['jsLibs']) . ' ' . strlen($params['jsFooterFiles']) . ' ' . strlen($params['jsFooterInline']) . ' -->';
        $params['footerData'][] = '<!-- footer -->';
    }
}

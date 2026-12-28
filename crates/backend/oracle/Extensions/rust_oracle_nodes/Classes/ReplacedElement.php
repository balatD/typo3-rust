<?php

namespace TYPO3Tests\RustOracleNodes;

use TYPO3\CMS\Backend\Form\Element\AbstractFormElement;

final class ReplacedElement extends AbstractFormElement
{
    public function render(): array
    {
        $result = $this->initializeResultArray();
        $result['html'] = $this->wrapWithFieldsetAndLegend('<em>' . htmlspecialchars((string)$this->data['parameterArray']['itemFormElValue']) . '</em>');
        return $result;
    }
}

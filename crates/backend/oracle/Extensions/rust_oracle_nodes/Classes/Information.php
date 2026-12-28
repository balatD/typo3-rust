<?php

namespace TYPO3Tests\RustOracleNodes;

use TYPO3\CMS\Backend\Form\AbstractNode;

final class Information extends AbstractNode
{
    public function render(): array
    {
        $result = $this->initializeResultArray();
        $text = $this->data['renderData']['fieldInformationOptions']['text'] ?? '';
        $result['html'] = '<div><span>' . htmlspecialchars($text) . '</span></div>';
        return $result;
    }
}

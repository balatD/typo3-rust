<?php

namespace TYPO3Tests\RustOracleNodes;

use TYPO3\CMS\Backend\Form\Element\AbstractFormElement;
use TYPO3\CMS\Backend\Routing\UriBuilder;
use TYPO3\CMS\Core\Imaging\IconFactory;
use TYPO3\CMS\Core\Imaging\IconSize;
use TYPO3\CMS\Core\Page\JavaScriptModuleInstruction;

/**
 * Shows what a node reads: other fields, dates, the TCA of other fields, icons, labels, the request.
 */
final class SummaryElement extends AbstractFormElement
{
    protected $defaultFieldWizard = [
        'localizationStateSelector' => ['renderType' => 'localizationStateSelector'],
    ];

    public function __construct(
        private readonly IconFactory $iconFactory,
        private readonly UriBuilder $uriBuilder,
    ) {}

    public function render(): array
    {
        $result = $this->initializeResultArray();
        $information = $this->renderFieldInformation();
        $result = $this->mergeChildReturnIntoExistingResult($result, $information, false);
        $control = $this->renderFieldControl();
        $result = $this->mergeChildReturnIntoExistingResult($result, $control, false);
        $wizard = $this->renderFieldWizard();
        $result = $this->mergeChildReturnIntoExistingResult($result, $wizard, false);

        $row = $this->data['databaseRow'];
        $title = $this->data['processedTca']['columns']['title']['config'];
        $child = $this->data;
        $child['renderType'] = 'radio';
        $child['containerFieldName'] = 'choice';
        $child['parameterArray']['itemFormElName'] .= '[choice]';
        $child['parameterArray']['itemFormElValue'] = 2;
        $child['parameterArray']['fieldChangeFunc'] = [];
        $child['parameterArray']['fieldConf']['label'] = 'Choice';
        $child['parameterArray']['fieldConf']['config']['items'] = [['label' => 'One', 'value' => 1], ['label' => 'Two', 'value' => 2]];
        $choice = $this->nodeFactory->create($child)->render();
        $result = $this->mergeChildReturnIntoExistingResult($result, $choice);

        $facts = [
            $this->data['command'],
            $this->data['fieldName'],
            $row['title'],
            $row['day'] ? (string)$row['day']->getTimestamp() : 'no day',
            $title['size'] . '/' . $title['max'] . '/' . ($title['required'] ? 'required' : 'optional'),
            $this->data['request']->getAttribute('normalizedParams')->isHttps() ? 'https' : 'http',
            $this->getLanguageService()->sL('core.core:labels.edit'),
            $this->getBackendUser()->user['username'],
            (string)$this->formMaxWidth(10),
        ];
        $id = 'summary-' . $this->data['fieldName'];
        $result['html'] = $this->wrapWithFieldsetAndLegend(implode(LF, [
            $this->renderLabel($id),
            $information['html'],
            '<p id="' . $id . '">' . htmlspecialchars(implode('|', $facts)) . '</p>',
            $this->iconFactory->getIcon('actions-open', IconSize::SMALL)->render(),
            '<a href="' . htmlspecialchars((string)$this->uriBuilder->buildUriFromRoute('show_item', ['table' => 'pages', 'uid' => 1])) . '">Info</a>',
            $control['html'],
            $wizard['html'],
            $result['html'],
        ]));
        $result['javaScriptModules'][] = JavaScriptModuleInstruction::create('@typo3/backend/copy-to-clipboard.js');
        $result['javaScriptModules'][] = JavaScriptModuleInstruction::create('@typo3/backend/form-engine/element/json-element.js', 'JsonElement')->instance($id);
        $result['stylesheetFiles'][] = 'EXT:backend/Resources/Public/Css/backend.css';
        $result['additionalInlineLanguageLabelFiles'][] = 'EXT:core/Resources/Private/Language/locallang_core.xlf';
        $result['inlineData'] = ['oracle' => ['summary' => $row['title']]];
        return $result;
    }
}

<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Backend;

/**
 * The user sessions of a recording with step-up authentication.
 */
final class SudoModeRecording
{
    /**
     * Claims hold the whole request with its server parameters; what matters is what is replayed.
     */
    public static function sessions(array $tables): array
    {
        foreach ($tables['be_sessions'] as &$row) {
            $data = @unserialize((string)$row['ses_data'], ['allowed_classes' => false]);
            if (!is_array($data) || !isset($data['backend.sudo-mode.claim'])) {
                continue;
            }
            $claims = json_decode($data['backend.sudo-mode.claim'], true);
            foreach ($claims as &$claim) {
                $claim['instruction'] = array_intersect_key($claim['instruction'], ['method' => 0, 'parsedBody' => 0]);
            }
            unset($claim);
            $data['backend.sudo-mode.claim'] = $claims;
            $row['ses_data'] = json_encode($data);
        }
        return $tables;
    }
}

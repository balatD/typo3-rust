<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracle\Extbase;

use TYPO3\CMS\Core\Core\Environment;
use TYPO3\CMS\Core\Http\UploadedFile;
use TYPO3\CMS\Core\Package\PackageManager;
use TYPO3\CMS\Core\Utility\ArrayUtility;
use TYPO3\CMS\Core\Utility\GeneralUtility;

/**
 * What the recordings of plugins and modules share: uploaded files, what is stored of them, and
 * the persistence configuration.
 */
trait ExtbaseRecording
{
    /**
     * The merged "Configuration/Extbase/Persistence/Classes.php" of all packages.
     */
    protected static function persistenceClasses(PackageManager $packageManager): array
    {
        $classes = [];
        foreach ($packageManager->getActivePackages() as $package) {
            $file = $package->getPackagePath() . 'Configuration/Extbase/Persistence/Classes.php';
            if (file_exists($file)) {
                ArrayUtility::mergeRecursiveWithOverrule($classes, require $file, true, false);
            }
        }
        return $classes;
    }

    /**
     * The files of a step by form field, each with its 'source' below the repository and client 'name'.
     */
    protected function uploadedFiles(array $files): array
    {
        $uploaded = [];
        foreach (array_values($files) as $index => $file) {
            $path = Environment::getPublicPath() . '/typo3temp/upload-' . $index;
            GeneralUtility::mkdir_deep(dirname($path));
            copy(rtrim(ORIGINAL_ROOT, '/') . '/' . $file['source'], $path);
            touch($path, 1733400000);
            clearstatcache();
            $object = new UploadedFile($path, (int)filesize($path), UPLOAD_ERR_OK, $file['name'], 'application/octet-stream');
            $names = [];
            parse_str(array_keys($files)[$index] . '=file', $names);
            array_walk_recursive($names, static function (mixed &$value) use ($object): void {
                $value = $object;
            });
            $uploaded = array_merge_recursive($uploaded, $names);
        }
        return $uploaded;
    }

    /**
     * The records of EXT:extbase_upload with their files, and the files on the disk.
     *
     * @param \Closure(string): array $rows
     */
    protected static function uploads(\Closure $rows): array
    {
        $stored = [];
        foreach (glob(Environment::getPublicPath() . '/fileadmin/user_upload/*') as $file) {
            if (is_file($file)) {
                $stored[] = basename($file) . ' ' . sha1_file($file);
            }
        }
        return [
            'items' => $rows('SELECT * FROM tx_extbaseupload_domain_model_singlefile ORDER BY uid'),
            // creation_date is the change time of the inode
            'files' => $rows("SELECT uid, pid, missing, storage, type, identifier, identifier_hash, folder_hash, extension, mime_type, name, sha1, size, modification_date FROM sys_file WHERE identifier LIKE '/user_upload/%' ORDER BY uid"),
            'references' => $rows('SELECT * FROM sys_file_reference ORDER BY uid'),
            'stored' => $stored,
        ];
    }
}

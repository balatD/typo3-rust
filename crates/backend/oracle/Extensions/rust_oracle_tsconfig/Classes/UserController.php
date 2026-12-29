<?php

declare(strict_types=1);

namespace TYPO3\CMS\RustOracleTsconfig;

use Psr\Http\Message\ResponseInterface;
use Psr\Http\Message\ServerRequestInterface;
use Symfony\Component\DependencyInjection\Attribute\Autoconfigure;
use TYPO3\CMS\Core\Http\JsonResponse;

#[Autoconfigure(public: true)]
final readonly class UserController
{
    /** What the TSconfig made of the user, and what was logged on the way */
    public function showAction(ServerRequestInterface $request): ResponseInterface
    {
        $user = $GLOBALS['BE_USER'];
        $tsConfig = $user->getTSConfig();
        return new JsonResponse([
            'user' => $user->user['username'],
            'tsConfig' => isset($request->getQueryParams()['all']) ? $tsConfig : ($tsConfig['oracle.'] ?? null),
            'groups' => $user->userGroupsUID,
            'webmounts' => $user->groupData['webmounts'],
            'isAdmin' => $user->isAdmin(),
            'fields' => $user->groupData['non_exclude_fields'],
            'modify' => $user->groupData['tables_modify'],
            'files' => $user->getFilePermissions(),
            'log' => ConditionLog::take(),
        ]);
    }
}

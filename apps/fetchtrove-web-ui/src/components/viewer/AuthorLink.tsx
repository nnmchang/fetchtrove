import { Link } from 'react-router-dom'
import { libraryFolderHref } from '../../libraryManager'
import type { LibraryFolder } from '../../types'

/** 作者名。作品が一覧のフォルダに属していれば、押すとその作者・クリエイターの作品一覧を開く。 */
export default function AuthorLink({ author, folder }: { author: string; folder: LibraryFolder | null }) {
  if (!folder) return author
  return (
    <Link
      to={libraryFolderHref(folder)}
      title={`${author}の作品一覧(${folder.source.label})`}
      style={{ color: 'inherit', textDecoration: 'underline', textDecorationStyle: 'dotted', textUnderlineOffset: 3 }}
    >
      {author}
    </Link>
  )
}

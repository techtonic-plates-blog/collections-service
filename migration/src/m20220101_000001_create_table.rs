use sea_orm_migration::{
    prelude::{extension::postgres::Type, *},
    schema::*,
    sea_orm::{EnumIter, Iterable, Statement},
};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Users::Table)
                    .if_not_exists()
                    .col(uuid(Users::Id).primary_key())
                    .to_owned(),
            )
            .await?;

        manager
            .create_type(
                Type::create()
                    .as_enum(DataTypes)
                    .values(DataTypesVariants::iter())
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(Collections::Table)
                    .if_not_exists()
                    .col(
                        uuid(Collections::Id)
                            .primary_key()
                            .default(Expr::cust("gen_random_uuid()")),
                    )
                    .col(uuid(Collections::CreatedBy).not_null())
                    .col(string(Collections::Name).not_null().unique_key().to_owned())
                    .col(date_time(Collections::CreatedAt).default(Expr::current_timestamp()))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-collections-created_by")
                            .from(Collections::Table, Collections::CreatedBy)
                            .to(Users::Table, Users::Id),
                    )
                    .to_owned(),
            )
            .await?;

        manager.get_connection()
            .execute(
                Statement::from_sql_and_values(manager.get_database_backend(), 
                r#"CREATE INDEX "idx-collections-full-text" ON "collections" USING gin(to_tsvector('english', name))"#, vec![])
            ).await?;

        manager
            .create_table(
                Table::create()
                    .table(Fields::Table)
                    .if_not_exists()
                    .col(
                        uuid(Fields::Id)
                            .primary_key()
                            .default(Expr::cust("gen_random_uuid()")),
                    )
                    .col(uuid(Fields::CollectionId).not_null())
                    .col(string(Fields::Name).not_null())
                    .col(enumeration(
                        Fields::DataType,
                        DataTypes,
                        DataTypesVariants::iter(),
                    ))
                    .col(date_time(Fields::CreatedAt).default(Expr::current_timestamp()))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-fields-collection_id")
                            .from(Fields::Table, Fields::CollectionId)
                            .to(Collections::Table, Collections::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .index(
                        Index::create()
                            .name("idx-fields-unique-name-collection_id")
                            .unique()
                            .col(Fields::Name)
                            .col(Fields::CollectionId),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(Entries::Table)
                    .if_not_exists()
                    .col(
                        uuid(Entries::Id)
                            .primary_key()
                            .default(Expr::cust("gen_random_uuid()")),
                    )
                    .col(date_time(Entries::CreatedAt).default(Expr::current_timestamp()))
                    .col(uuid(Entries::CreatedBy).not_null())
                    .col(uuid(Entries::CollectionId).not_null())
                    .col(string(Entries::Indentifier))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entries-created_by")
                            .from(Entries::Table, Entries::CreatedBy)
                            .to(Users::Table, Users::Id),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entries-collection_id")
                            .from(Entries::Table, Entries::CollectionId)
                            .to(Collections::Table, Collections::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .index(
                        Index::create()
                            .name("idx-entries-unique-collection_id-identifier")
                            .unique()
                            .col(Entries::CollectionId)
                            .col(Entries::Indentifier),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(EntryFields::Table)
                    .if_not_exists()
                    .col(
                        uuid(EntryFields::Id)
                            .primary_key()
                            .default(Expr::cust("gen_random_uuid()")),
                    )
                    .col(uuid(EntryFields::EntryId).not_null())
                    .col(uuid(EntryFields::FieldId).not_null())
                    .col(json_binary(EntryFields::Value).not_null())
                    .col(date_time(EntryFields::CreatedAt).default(Expr::current_timestamp()))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entry_fields-entry_id")
                            .from(EntryFields::Table, EntryFields::EntryId)
                            .to(Entries::Table, Entries::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entry_fields-field_id")
                            .from(EntryFields::Table, EntryFields::FieldId)
                            .to(Fields::Table, Fields::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .index(
                        Index::create()
                            .name("idx-entry_fields-unique-entry_id-field_id")
                            .unique()
                            .col(EntryFields::EntryId)
                            .col(EntryFields::FieldId),
                    )
                    
                    .to_owned(),
            )
            .await?;
        // Create full-text search index for text values only (excluding keys)
        manager.get_connection().execute(
            Statement::from_sql_and_values(manager.get_database_backend(), 
            r#"CREATE INDEX "idx-entry_fields-text-search" ON "entry_fields" USING gin(to_tsvector('english', value))"#, vec![])
        ).await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(EntryFields::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Entries::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Fields::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Collections::Table).to_owned())
            .await?;
        manager
            .drop_type(Type::drop().name(DataTypes).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Users::Table).to_owned())
            .await?;

        Ok(())
    }
}

#[derive(DeriveIden)]
enum Users {
    Id,
    Table,
}

#[derive(DeriveIden)]
enum Collections {
    Id,
    Table,
    CreatedBy,
    Name,
    CreatedAt,
}

#[derive(DeriveIden)]
struct DataTypes;

#[derive(DeriveIden, EnumIter)]
enum DataTypesVariants {
    Text,
    TypstText,
    Boolean,
    Number,
    Relation,
    RelationMany,
    DateTime,
    TextList,
    NumberList,
}

#[derive(DeriveIden)]
enum Fields {
    Id,
    Table,
    CollectionId,
    Name,
    DataType,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Entries {
    Id,
    Table,
    CreatedAt,
    CreatedBy,
    CollectionId,
    Indentifier,
}

#[derive(DeriveIden)]
enum EntryFields {
    Id,
    Table,
    EntryId,
    FieldId,
    Value,
    CreatedAt,
}
